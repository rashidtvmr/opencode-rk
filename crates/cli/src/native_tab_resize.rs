#![forbid(unsafe_code)]
//! Bounded, production-independent vertical tab rail resize state.
//!
//! This mirrors OpenCode's `createPaneResize`: a left-button press owns the
//! gesture, drag clamps the preferred width, release commits only the final
//! value, and a second boundary click restores the default width.

pub const MIN_WIDTH: u16 = 5;
pub const MAX_WIDTH: u16 = 72;
pub const CONTENT_MIN_WIDTH: u16 = 44;

use rustix::{fs as rfs, process::getuid};
use serde_json::{Map, Value};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// Bound on the shared layout state file, matching `native_ui_preferences`'s
/// `MAX_STATE_BYTES`. Oversized or corrupt state is ignored rather than parsed,
/// so it can never grow or stall the live loop.
const STATE_MAX_BYTES: usize = 64 * 1024;
/// A pane width is clamped by `clamp_session_pane_width`, whose upper bound is
/// `max(floor(total/2), total - 44)` — it can exceed the 72-column rail bound.
/// Persistence only guards against absurd/corrupt values; the model re-clamps
/// on read (`ui/pane-resize.ts:21`).
const PANE_STATE_MIN: u16 = 1;
const PANE_STATE_MAX: u16 = 4096;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// LAY-13 security: `data_dir/state/kv.json` is the SAME file every other
/// persisted TUI setting mutates through `native_ui_preferences`' hardened
/// `StateLocation`. A raw `std::fs` read/write here would follow a replaced or
/// symlinked path and could truncate the whole shared file on a crash/short
/// write (losing tab layout, theme, rail width and permission state). This is a
/// local copy of that anchored pattern: a no-follow directory walk from `/`, a
/// retained no-follow file identity, and a private 0600 temp file that is
/// fsynced and atomically `renameat`-ed into place only after re-validating the
/// destination. It is replicated here because the write grant does not extend
/// to `native_ui_preferences.rs`.
struct PaneStateLocation {
    path: PathBuf,
    directory: File,
    name: std::ffi::OsString,
    original: Option<(u64, u64)>,
}

impl PaneStateLocation {
    fn open(path: &Path, create: bool) -> Result<Option<Self>, String> {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|_| "pane state working directory unavailable")?
                .join(path)
        };
        // macOS exposes these system-owned aliases as symlinks. Rewrite only
        // their exact leading components; arbitrary caller symlinks still go
        // through the anchored NOFOLLOW walk below and are rejected.
        #[cfg(target_os = "macos")]
        let path = {
            let mut physical = path.clone();
            for (alias, target) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
                if let Ok(relative) = path.strip_prefix(alias) {
                    physical = Path::new(target).join(relative);
                    break;
                }
            }
            physical
        };
        if path.as_os_str().len() > 32768 || path.components().count() > 128 {
            return Err("pane state path exceeds bounds".into());
        }
        let name = path
            .file_name()
            .ok_or("invalid pane state filename")?
            .to_owned();
        let parent = path.parent().ok_or("pane state parent unavailable")?;
        let flags = rfs::OFlags::RDONLY
            | rfs::OFlags::DIRECTORY
            | rfs::OFlags::NOFOLLOW
            | rfs::OFlags::CLOEXEC;
        let mut directory = File::from(
            rfs::open("/", flags, rfs::Mode::empty())
                .map_err(|_| "unable to anchor pane state directory")?,
        );
        for component in parent.components() {
            let component = match component {
                Component::RootDir | Component::CurDir => continue,
                Component::Normal(name) => name,
                _ => return Err("pane state path traversal refused".into()),
            };
            let opened = match rfs::openat(&directory, component, flags, rfs::Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) if create => {
                    match rfs::mkdirat(&directory, component, rfs::Mode::from_raw_mode(0o700)) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(_) => {
                            return Err("unable to create anchored pane state directory".into());
                        }
                    }
                    rfs::openat(&directory, component, flags, rfs::Mode::empty())
                        .map_err(|_| "unsafe pane state directory replacement")?
                }
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(_) => return Err("unsafe pane state directory component".into()),
            };
            directory = File::from(opened);
        }
        let metadata = directory
            .metadata()
            .map_err(|_| "unable to inspect pane state parent")?;
        if metadata.uid() != getuid().as_raw() || metadata.mode() & 0o022 != 0 {
            return Err("pane state parent ownership or permissions refused".into());
        }
        let original = Self::identity(&directory, &name)?;
        Ok(Some(Self {
            path,
            directory,
            name,
            original,
        }))
    }

    fn identity(directory: &File, name: &std::ffi::OsStr) -> Result<Option<(u64, u64)>, String> {
        match rfs::statat(directory, name, rfs::AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(_) => Err("unable to inspect anchored pane state".into()),
            Ok(stat) => {
                if rfs::FileType::from_raw_mode(stat.st_mode) != rfs::FileType::RegularFile
                    || stat.st_nlink != 1
                    || stat.st_uid != getuid().as_raw()
                {
                    return Err("unsafe pane state destination".into());
                }
                Ok(Some((stat.st_dev as u64, stat.st_ino as u64)))
            }
        }
    }

    fn read(&self) -> Result<Map<String, Value>, String> {
        if self.original.is_none() {
            return Ok(Map::new());
        }
        let file = File::from(
            rfs::openat(
                &self.directory,
                &self.name,
                rfs::OFlags::RDONLY
                    | rfs::OFlags::NOFOLLOW
                    | rfs::OFlags::NONBLOCK
                    | rfs::OFlags::CLOEXEC,
                rfs::Mode::empty(),
            )
            .map_err(|_| "unable to open anchored pane state")?,
        );
        let metadata = file
            .metadata()
            .map_err(|_| "unable to inspect opened pane state")?;
        if !metadata.is_file()
            || metadata.nlink() != 1
            || metadata.uid() != getuid().as_raw()
            || Some((metadata.dev(), metadata.ino())) != self.original
            || metadata.len() > STATE_MAX_BYTES as u64
        {
            return Err("pane state changed or exceeds bounds".into());
        }
        let mut bytes = Vec::new();
        file.take(STATE_MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "unable to read anchored pane state")?;
        if bytes.len() > STATE_MAX_BYTES {
            return Err("pane state exceeds bounds".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "invalid pane state JSON".into())
    }

    fn validate(&self) -> Result<(), String> {
        let current = Self::open(&self.path, false)?.ok_or("pane state parent disappeared")?;
        let current_meta = current
            .directory
            .metadata()
            .map_err(|_| "unable to inspect pane state parent")?;
        let held_meta = self
            .directory
            .metadata()
            .map_err(|_| "unable to inspect anchored pane parent")?;
        if (current_meta.dev(), current_meta.ino()) != (held_meta.dev(), held_meta.ino())
            || current.original != self.original
        {
            return Err("pane state destination changed".into());
        }
        Ok(())
    }

    fn write(&self, state: Map<String, Value>) -> Result<(), String> {
        let bytes = serde_json::to_vec(&state).map_err(|_| "unable to encode pane state")?;
        if bytes.len() > STATE_MAX_BYTES {
            return Err("pane state exceeds size limit".into());
        }
        self.validate()?;
        let temporary = format!(
            ".pane-kv.json.{}.{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        );
        let file = rfs::openat(
            &self.directory,
            temporary.as_str(),
            rfs::OFlags::WRONLY
                | rfs::OFlags::CREATE
                | rfs::OFlags::EXCL
                | rfs::OFlags::NOFOLLOW
                | rfs::OFlags::CLOEXEC,
            rfs::Mode::from_raw_mode(0o600),
        )
        .map_err(|_| "unable to create private anchored pane state")?;
        let mut file = File::from(file);
        let result = (|| {
            file.write_all(&bytes)
                .map_err(|_| "unable to write pane state")?;
            file.sync_all().map_err(|_| "unable to sync pane state")?;
            self.validate()?;
            rfs::renameat(
                &self.directory,
                temporary.as_str(),
                &self.directory,
                &self.name,
            )
            .map_err(|_| "unable to replace anchored pane state")?;
            self.directory
                .sync_all()
                .map_err(|_| "unable to sync pane state parent")?;
            Ok(())
        })();
        if result.is_err() {
            let _ = rfs::unlinkat(&self.directory, temporary.as_str(), rfs::AtFlags::empty());
        }
        result
    }
}

/// Read the committed right-pane width from `state["layout"]["paneWidth"]`.
/// An absent, malformed or out-of-range value yields `None`, so a corrupt
/// state file never seeds a degenerate pane. This is the LAY-13 persistence
/// counterpart of the rail width's `verticalTabsWidth`.
#[must_use]
pub fn load_pane_width(state_path: &Path) -> Option<u16> {
    let location = PaneStateLocation::open(state_path, false).ok()??;
    let state = location.read().ok()?;
    let raw = state.get("layout")?.get("paneWidth")?.as_u64()?;
    u16::try_from(raw)
        .ok()
        .filter(|width| (PANE_STATE_MIN..=PANE_STATE_MAX).contains(width))
}

/// Persist a committed right-pane width under `state["layout"]["paneWidth"]`.
/// The value is validated against [`PANE_STATE_MIN`]/[`PANE_STATE_MAX`] before
/// it touches disk, so a buggy caller cannot write an out-of-range width.
/// Existing state keys are preserved (read-modify-write) through the same
/// anchored no-follow + atomic-rename path as every other `kv.json` mutation.
pub fn persist_pane_width(state_path: &Path, width: u16) -> Result<(), String> {
    if !(PANE_STATE_MIN..=PANE_STATE_MAX).contains(&width) {
        return Err("invalid right-pane width".into());
    }
    let location =
        PaneStateLocation::open(state_path, true)?.ok_or("pane state parent unavailable")?;
    let mut state = location.read()?;
    let layout = state
        .entry("layout".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let layout = layout
        .as_object_mut()
        .ok_or("pane state.layout is not an object")?;
    layout.insert("paneWidth".to_owned(), Value::from(width));
    location.write(state)
}

/// LAY-13: outcome of one pointer event dispatched through the live
/// right-pane resize producer. `committed` is `Some(width)` only on a real
/// drag release or a double-click reset, so a plain click on the band never
/// reserves/persists a width (`component/session-frame.tsx:56-65`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaneResizeMouseOutcome {
    pub consumed: bool,
    pub committed: Option<u16>,
}

/// LAY-13: the single pointer dispatcher used by the live mouse loop, shared
/// with its unit test so the test exercises the exact production path. `hit`
/// is the painted 2-cell handle hit test; an owned drag keeps consuming motion
/// even while the pointer leaves the band (the `PaneResize` captures it).
pub fn dispatch_pane_resize_mouse(
    pane: &mut crate::native_pane_resize::PaneResize,
    hit: bool,
    kind: u8,
    x: u16,
    now_ms: u64,
    available_w: u16,
    terminal_w: u16,
) -> PaneResizeMouseOutcome {
    // Hover moves open/close the 1-cell highlight; a drag keeps the highlight
    // lit even after the pointer leaves the band.
    if kind == 7 {
        if hit {
            pane.on_mouse_over();
        } else {
            pane.on_mouse_out();
        }
    }
    let consumed = hit || pane.resizing() || (kind == 7 && pane.hovered());
    if !consumed {
        return PaneResizeMouseOutcome {
            consumed: false,
            committed: None,
        };
    }
    pane.set_geometry(available_w, terminal_w);
    if pane.resizing() {
        match kind {
            // Left-button drag motion (`ui/pane-resize.ts:66-72`).
            1 => {
                pane.on_mouse_drag(x);
                PaneResizeMouseOutcome {
                    consumed: true,
                    committed: None,
                }
            }
            // Drag end (`ui/pane-resize.ts:31-39`): only a gesture that actually
            // moved commits a width. A plain click arms the double-click latch
            // and must NOT resize the live pane or write `kv.json`.
            2 => {
                let handled = pane.on_mouse_drag_end(x, now_ms);
                let committed = if handled && pane.moved() {
                    Some(pane.size())
                } else {
                    None
                };
                PaneResizeMouseOutcome {
                    consumed: true,
                    committed,
                }
            }
            _ => PaneResizeMouseOutcome {
                consumed: true,
                committed: None,
            },
        }
    } else if kind == 0 {
        // `on_mouse_down` itself consults `double_click_armed`; a second
        // boundary press inside 300 ms resets to the live default width and
        // ends without owning a drag.
        let reset_pending = pane.double_click_armed(now_ms);
        pane.on_mouse_down(crate::native_pane_resize::PaneMouseButton::Left, now_ms);
        let committed = if reset_pending && !pane.resizing() {
            Some(pane.size())
        } else {
            None
        };
        PaneResizeMouseOutcome {
            consumed: true,
            committed,
        }
    } else {
        PaneResizeMouseOutcome {
            consumed: true,
            committed: None,
        }
    }
}

#[must_use]
pub fn clamp_width(width: u16, total: u16) -> u16 {
    width.max(MIN_WIDTH).min(MAX_WIDTH).min(total.saturating_sub(CONTENT_MIN_WIDTH).max(MIN_WIDTH))
}

#[must_use]
pub fn fits_vertical(total: u16, width: u16) -> bool {
    u32::from(total) >= u32::from(width) + 64
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResizeState {
    preferred: u16,
    default: u16,
    pressed: bool,
    moved: bool,
    last_click: Option<u64>,
}

impl ResizeState {
    #[must_use]
    pub fn new(value: u16, default: u16, total: u16) -> Self {
        let _ = total;
        Self { preferred: value.clamp(MIN_WIDTH, MAX_WIDTH), default: default.clamp(MIN_WIDTH, MAX_WIDTH), pressed: false, moved: false, last_click: None }
    }

    #[must_use]
    pub const fn preferred(self) -> u16 { self.preferred }

    #[must_use]
    pub const fn is_resizing(self) -> bool { self.pressed }

    #[must_use]
    pub fn size(self, total: u16) -> u16 { clamp_width(self.preferred, total) }

    /// Boundary contains the one-cell handle at `width - 1 ..= width`.
    #[must_use]
    pub fn contains(x: u16, width: u16) -> bool { x >= width.saturating_sub(1) && x <= width }

    /// Returns true when the boundary consumes this press. A double-click
    /// commits a reset immediately and leaves `is_resizing()` false.
    pub fn press(&mut self, now_ms: u64, x: u16, total: u16) -> bool {
        let width = self.size(total);
        if !Self::contains(x, width) { return false; }
        if self.last_click.is_some_and(|last| now_ms.saturating_sub(last) < 300) {
            self.last_click = None;
            self.pressed = false;
            self.moved = false;
            self.preferred = self.default;
            return true;
        }
        self.pressed = true;
        self.moved = false;
        true
    }

    pub fn drag(&mut self, x: u16, total: u16) -> Option<u16> {
        if !self.pressed { return None; }
        self.moved = true;
        self.last_click = None;
        self.preferred = clamp_width(x.saturating_add(1), total);
        Some(self.preferred)
    }

    pub fn release(&mut self, now_ms: u64, x: u16, total: u16) -> Option<u16> {
        if !self.pressed { return None; }
        let value = if self.moved { clamp_width(x.saturating_add(1), total) } else { self.size(total) };
        self.preferred = value;
        self.pressed = false;
        self.last_click = (!self.moved).then_some(now_ms);
        self.moved = false;
        Some(value)
    }

    pub fn cancel(&mut self) { self.pressed = false; self.moved = false; self.last_click = None; }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn clamp_and_fit_match_upstream_layout() {
        assert_eq!(clamp_width(0, 120), 5);
        assert_eq!(clamp_width(100, 120), 72);
        assert_eq!(clamp_width(42, 54), 10);
        assert!(fits_vertical(69, 5));
        assert!(!fits_vertical(68, 5));
        assert!(fits_vertical(106, 42));
    }
    /// LAY-04. The live rail-resize clamp respects the exact 5/72 bounds and the
    /// 44-column content minimum (`ui/layout.ts:2-5,15-20`):
    /// `max(5, min(width, 72, total - 44))`. The compact transition at 11/12 is
    /// owned by the rail renderer (`native_tab_rail::COMPACT_BREAKPOINT`).
    #[test] fn lay_04_clamp_respects_five_seventy_two_and_content_min_forty_four() {
        // Lower bound 5, upper bound 72.
        assert_eq!(clamp_width(0, 200), MIN_WIDTH);
        assert_eq!(clamp_width(1, 200), MIN_WIDTH);
        assert_eq!(clamp_width(MIN_WIDTH, 200), 5);
        assert_eq!(clamp_width(MAX_WIDTH, 200), 72);
        assert_eq!(clamp_width(200, 200), 72);
        // min-content 44: `min(width, 72, total - 44)`, floored at 5.
        assert_eq!(clamp_width(72, CONTENT_MIN_WIDTH + MAX_WIDTH), 72, "total - 44 = 72");
        assert_eq!(clamp_width(72, CONTENT_MIN_WIDTH + MAX_WIDTH - 1), 71, "total - 44 = 71");
        // `total - 44` at or below the compact floor saturates at MIN_WIDTH.
        assert_eq!(clamp_width(72, CONTENT_MIN_WIDTH + MIN_WIDTH - 1), MIN_WIDTH, "total - 44 = 4");
        assert_eq!(clamp_width(72, 30), MIN_WIDTH, "total < 44 saturates");
    }
    #[test] fn drag_release_cancel_and_double_click_are_owned() {
        let mut state = ResizeState::new(42, 42, 120);
        assert!(state.press(1000, 41, 120));
        assert_eq!(state.drag(4, 120), Some(5));
        assert_eq!(state.release(1100, 4, 120), Some(5));
        assert_eq!(state.preferred(), 5);
        assert!(state.press(2000, 4, 120));
        state.cancel();
        assert_eq!(state.release(2050, 4, 120), None);
        assert!(state.press(3000, 4, 120));
        assert_eq!(state.release(3050, 4, 120), Some(5));
        assert!(state.press(3100, 4, 120));
        assert_eq!(state.preferred(), 42);
    }

    fn unique_state_path(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("oc2-lay13-{tag}-{}-{nanos}", std::process::id()))
    }

    /// LAY-13: the live producer persists the committed width. A release after
    /// a beyond-bounds drag writes the clamped width; a later boot reloads it
    /// and the model adopts the same size instead of reverting to its default.
    #[test]
    fn clamp_and_fit_live_pane_width_roundtrip() {
        use crate::native_pane_resize::PaneResize;
        let mut pane = PaneResize::new(120, 160, None);
        assert!(dispatch_pane_resize_mouse(&mut pane, true, 0, 100, 1_000, 120, 160).consumed);
        dispatch_pane_resize_mouse(&mut pane, true, 1, 0, 0, 120, 160);
        // Drag far left: from_mouse(0) = 159, clamped to the pane upper bound 76.
        let outcome = dispatch_pane_resize_mouse(&mut pane, true, 2, 0, 1_100, 120, 160);
        let committed = outcome.committed.expect("a real drag commits a width");
        assert_eq!(committed, 76);
        assert!((PANE_STATE_MIN..=PANE_STATE_MAX).contains(&committed));
        assert_eq!(committed, pane.size());

        let dir = unique_state_path("roundtrip");
        let path = dir.join("state.json");
        persist_pane_width(&path, committed).expect("persist committed width");
        assert_eq!(load_pane_width(&path), Some(committed));
        // A fresh process seeded from disk paints the same width.
        let boot = PaneResize::new(120, 160, load_pane_width(&path));
        assert_eq!(boot.size(), committed);
        // Out-of-range writes and reads fail closed.
        assert!(persist_pane_width(&path, PANE_STATE_MAX + 1).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// LAY-13 security: the shared `kv.json` is never followed through a
    /// symlink nor redirected by a path replacement — the same anchored
    /// no-follow guarantee `native_ui_preferences::StateLocation` enforces on
    /// every other mutation of this exact file. `identity` uses
    /// `SYMLINK_NOFOLLOW`, so a symlink is refused on both read and write.
    #[test]
    fn pane_width_state_refuses_symlink_redirection() {
        use std::os::unix::fs::symlink;
        let base = unique_state_path("symlink");
        std::fs::create_dir_all(&base).unwrap();
        let link = base.join("kv.json");
        let target = base.join("target.json");
        std::fs::write(&target, r#"{"layout":{"paneWidth":42}}"#).unwrap();
        symlink(&target, &link).unwrap();
        // Reads fail closed (no follow): a symlinked state cannot seed a pane.
        assert_eq!(load_pane_width(&link), None);
        // Writes fail closed before any redirect: the target is untouched.
        assert!(persist_pane_width(&link, 30).is_err());
        assert_eq!(
            load_pane_width(&target),
            Some(42),
            "the symlink target was not modified"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// LAY-13: down / drag / drag-end plus `double_click_armed` through the
    /// shared live dispatcher (the exact path the tui_entry mouse loop runs).
    /// A plain click does not persist; a real drag's release does.
    #[test]
    fn drag_release_cancel_live_pane_resize_producer() {
        use crate::native_pane_resize::PaneResize;
        let mut pane = PaneResize::new(120, 160, Some(60));
        // A press outside the painted handle is not consumed.
        assert!(!dispatch_pane_resize_mouse(&mut pane, false, 0, 10, 0, 120, 160).consumed);
        // A press on the handle starts the drag; no width is committed yet.
        let down = dispatch_pane_resize_mouse(&mut pane, true, 0, 99, 1_000, 120, 160);
        assert!(down.consumed);
        assert_eq!(down.committed, None);
        assert!(pane.resizing());
        // An owned drag keeps consuming motion even beyond the band, and the
        // release clamps and commits the out-of-bounds coordinate.
        let drag = dispatch_pane_resize_mouse(&mut pane, false, 1, u16::MAX, 0, 120, 160);
        assert!(drag.consumed);
        assert_eq!(drag.committed, None);
        assert!(pane.resizing());
        let up = dispatch_pane_resize_mouse(&mut pane, false, 2, u16::MAX, 1_100, 120, 160);
        assert!(up.consumed);
        let committed = up.committed.expect("a real drag persists its width");
        assert_eq!(committed, pane.size());
        assert!(!pane.resizing());

        // A plain release only arms the double-click latch; it does NOT resize
        // or persist (no drag motion happened).
        dispatch_pane_resize_mouse(&mut pane, true, 0, 99, 2_000, 120, 160);
        let plain = dispatch_pane_resize_mouse(&mut pane, true, 2, 99, 2_050, 120, 160);
        assert!(plain.consumed);
        assert_eq!(plain.committed, None, "a plain click is not a resize");
        assert!(pane.double_click_armed(2_100));
        assert!(!pane.double_click_armed(2_400));
        // A second press inside 300 ms resets to the live default without
        // owning another drag, and that reset width IS persisted.
        let reset = dispatch_pane_resize_mouse(&mut pane, true, 0, 99, 2_200, 120, 160);
        assert!(reset.consumed);
        assert!(!pane.resizing(), "double-click reset does not own a drag");
        assert_eq!(reset.committed, Some(pane.default_value()));
    }
}
