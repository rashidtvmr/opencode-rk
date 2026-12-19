# APP-001-FILE0600-SETUP-W4 Worklog

## Claim
- Task: APP-001-FILE0600-SETUP-W4
- Branch: lane/APP-001-FILE0600-SETUP-W4 (from 1065241)
- Session: ses_f1a0528cbffeGDCQsl2u0NBTjJ
- Owned file: crates/cli/src/main.rs
- Status: in-progress

## Source evidence (base 106524114decd58854fad737b5f322638739bb1c)
- `crates/cli/src/main.rs:227` - None command arm: routes via `app_start::plan_default_launch`
- `crates/cli/src/main.rs:234-235` - `daemon_client::discover_presence` and `daemon_client::creds_configured` called
- `crates/cli/src/daemon_client.rs:776-791` - `creds_configured` checks env vars only, returns `Some(false)` when none set
- `crates/cli/src/app_start.rs:337-339` - `needs_setup` returns true for NativeTui + view==Setup
- `crates/cli/src/onboarding.rs:348-354` - `AccountStore` trait: has_account, is_committed, stage_account, commit_account, remove_account
- `crates/cli/src/onboarding.rs:723-759` - `run_interactive<S: AccountStore>` drives setup flow from stdin-provided values
- `crates/providers/src/auth_store.rs:792-821` - `pub fn write_atomic_file(dest_path, data) -> Result<CredentialWriteResult, StoreError>` - PUBLIC, verified backend with 12/12 tests at d137a09
- `crates/providers/src/auth_store.rs:73-102` - `StoreBackend` enum with `File0600` variant and `mode()` method
- `crates/providers/src/lib.rs:9` - `pub mod auth_store` (public module)

## Frozen test
- `crates/cli/tests/installed_setup_file0600.rs` - SHA c99b15bca871f1258f4ae3c886a57cc108a695476083da057caeae7cec0d3e40
- Baseline: 2/5 pass, t01/t02 missing credentials dir, t04 symlink not rejected
- Runs installed `oc2 --data-dir <data>` through PTY with stdin input
- Input format: `<provider>\n<credential>\n<model>\n`
- Expects: `<data_dir>/credentials/<provider>.json` mode 0600, dir mode 0700
- Expects: no .tmp residue, key not leaked outside credential file
- Expects: partial setup creates no file, symlink rejection fails setup

## Target boundary
- Implement minimal PersistentAccountStore adapter in main.rs
- Wire setup caller for no-subcommand path when needs_setup(plan) is true
- Delegate durable write to existing `write_atomic_file` (NOT duplicating atomic filesystem logic)
- Preserve onboarding state machine and config-ingest code (main.rs:691-933)
- No secret echo/log in PTY output

## Decisions
- write_atomic_file is PUBLIC and verified; no backend seam needed
- CLI has providers path dep (Cargo.toml:27)
- Setup flow: read provider/credential/model from stdin lines, call onboarding::run_interactive, on commit write credential JSON via write_atomic_file
