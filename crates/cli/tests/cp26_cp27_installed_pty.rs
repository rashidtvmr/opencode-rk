#![forbid(unsafe_code)]
#![cfg(feature = "native")]
//! Trusted installed-PTY entry point for CP26/CP27.
//!
//! The controller runner supplies the already staged candidate binary/native
//! library and its attestation. This target only invokes the repository fixture;
//! it never builds, restages, hashes, or declares a candidate accepted.

use std::{
        env,
        fs,
        io::{Read, Write},
        path::PathBuf,
        process::{Command, Stdio},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    #[cfg(unix)]
    use std::os::unix::process::CommandExt;

    fn var(names: &[&str]) -> Option<String> {
        names.iter().find_map(|name| env::var(name).ok().filter(|value| !value.trim().is_empty()))
    }

    fn drain<R: Read + Send + 'static>(reader: R) -> mpsc::Receiver<String> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = reader;
            let mut bytes = Vec::new();
            let mut buffer = [0_u8; 16 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(length) if bytes.len() < 1024 * 1024 => {
                        let room = (1024 * 1024 - bytes.len()).min(length);
                        bytes.extend_from_slice(&buffer[..room]);
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
        });
        receiver
    }

    #[test]
    fn cp26_cp27_installed_pty() {
        let binary = var(&[
            "OC2_TEST_BINARY",
            "OC2_CANDIDATE_BINARY",
            "OC2_E2E_BIN",
            "OC2_NATIVE_BINARY",
        ])
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_oc2").to_owned());
        let library = var(&[
            "OC2_TEST_NATIVE_LIBRARY",
            "OC2_CANDIDATE_NATIVE_LIBRARY",
            "OC2_CANDIDATE_DYLIB",
            "OC2_E2E_NATIVE_LIBRARY",
            "MAC_OPENTUI_FIXTURE",
        ])
        .expect("trusted runner must supply the staged native library");
        let build_json = var(&[
            "OC2_TEST_BUILD_JSON",
            "OC2_CANDIDATE_BUILD_JSON",
            "OC2_E2E_BUILD_JSON",
            "OC2_NATIVE_BUILD_JSON",
            "OC2_BUILD_JSON",
        ]);
        let source_sha = var(&[
            "OC2_TEST_SOURCE_SHA",
            "OC2_CANDIDATE_SOURCE_SHA",
            "OC2_NATIVE_SOURCE_SHA",
            "OC2_SOURCE_SHA",
            "OC2_E2E_REVISION",
            "GIT_COMMIT",
        ]);
        let fixture = var(&[
            "OC2_TEST_FIXTURE",
            "OC2_CANDIDATE_FIXTURE",
            "OC2_E2E_FIXTURE",
            "OC2_NATIVE_FIXTURE",
        ])
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/e2e/native_cp26_cp27.py")
        });
        let output = var(&[
            "OC2_TEST_ARTIFACT_DIR",
            "OC2_CANDIDATE_ARTIFACT_DIR",
            "OC2_E2E_ARTIFACT_DIR",
            "OC2_NATIVE_ARTIFACT_DIR",
            "OC2_ARTIFACT_DIR",
            "OC2_PTY_ARTIFACT_DIR",
            "OC2_TEST_RECEIPT_DIR",
            "OC2_CANDIDATE_RECEIPT_DIR",
            "OC2_EVIDENCE_DIR",
        ])
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::temp_dir().join(format!("cp26-cp27-installed-{}", std::process::id()))
        });
        fs::create_dir_all(&output).expect("create CP26/CP27 evidence directory");
        assert!(PathBuf::from(&binary).is_file(), "candidate binary missing: {binary}");
        assert!(PathBuf::from(&library).is_file(), "candidate native library missing: {library}");
        assert!(fixture.is_file(), "CP26/CP27 fixture missing: {}", fixture.display());

        let mut command = Command::new("/usr/bin/python3");
        command
            .arg(&fixture)
            .arg("--binary")
            .arg(&binary)
            .arg("--native-library")
            .arg(&library)
            .arg("--output")
            .arg(&output);
        if let Some(path) = build_json {
            command.arg("--build-json").arg(path);
        }
        if let Some(sha) = source_sha {
            command.arg("--candidate-sha").arg(sha);
        }
        command
            .env("OC2_TEST_BINARY", &binary)
            .env("OC2_TEST_NATIVE_LIBRARY", &library)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().expect("spawn CP26/CP27 fixture");
        let group = child.id();
        let stdout = drain(child.stdout.take().expect("fixture stdout"));
        let stderr = drain(child.stderr.take().expect("fixture stderr"));
        let deadline = Instant::now() + Duration::from_secs(900);
        let mut timed_out = false;
        while child.try_wait().expect("poll CP26/CP27 fixture").is_none() {
            if Instant::now() >= deadline {
                timed_out = true;
                #[cfg(unix)]
                let _ = Command::new("/bin/kill")
                    .args(["-TERM", "--", &format!("-{group}")])
                    .status();
                let grace = Instant::now() + Duration::from_secs(3);
                while child.try_wait().expect("poll fixture cleanup").is_none() && Instant::now() < grace {
                    thread::sleep(Duration::from_millis(25));
                }
                if child.try_wait().expect("poll fixture cleanup").is_none() {
                    #[cfg(unix)]
                    let _ = Command::new("/bin/kill")
                        .args(["-KILL", "--", &format!("-{group}")])
                        .status();
                    let _ = child.kill();
                }
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let status = child.wait().expect("reap CP26/CP27 fixture");
        let stdout = stdout.recv_timeout(Duration::from_secs(3)).expect("fixture stdout drain");
        let stderr = stderr.recv_timeout(Duration::from_secs(3)).expect("fixture stderr drain");
        assert!(!timed_out, "CP26/CP27 fixture exceeded 900 seconds\n{stdout}\n{stderr}");
        assert!(status.success(), "CP26/CP27 fixture failed ({status})\n{stdout}\n{stderr}");
        assert!(
            stdout.lines().any(|line| line == "cp26/cp27 installed PTY: PASS"),
            "missing exact success marker\n{stdout}\n{stderr}"
        );
        let _ = writeln!(std::io::stdout(), "{stdout}");
}
