# Provider auth method selection UI - implementation plan

## Scope

Own `crates/cli/src/native_setup.rs` ONLY + new test
`tests/e2e/native_provider_browser_auth.py` + this scratch doc.

Parent (`main/server/tui_entry/sharedview`) is the integrator of the patch;
this subagent does NOT touch `tui_entry.rs`.

## Current state

`native_setup.rs` currently owns model picker state: `Dialog` enum with
`None/Provider/ProviderId/BaseUrl/ApiKey/Model`, `catalogue`,
`selected_with_sources`, `startup_provider`, `ModelLoad` (async provider
model discovery via `GET /api/providers/{provider}/models`), and
`save_model` (persists to `state/opencode/model.json`).

`tui_entry.rs` owns the actual input/rendering loop. The existing provider
setup flow (tui_entry.rs:5744-5931) goes Provider -> (custom: ProviderId
-> BaseUrl) -> ApiKey -> Model. For non-openai, the API key dialog sends
`PUT /api/providers/{id}` (save_custom_provider) then loads models.
For openai, it sends `PUT /auth/openai` with `{"type":"api","key":...}`.

`save_provider_auth` (lib.rs:430-445) only handles `body.kind == "api"`.
The `/auth/{provider}` route is PUT-only and only accepts API keys today.

## Requirement

Add a new `AuthMethod` dialog variant to `native_setup.rs` that:

1. Displays provider-SUPPORTED auth methods from the backend
   (`/api/providers` returns provider metadata; the daemon's
   `list_custom_providers` and the auth store expose what methods a
   provider supports). Do NOT hardcode per-provider OAuth.
2. Lets the user pick a method (e.g., "API key", "Browser/OAuth").
3. After explicit user choice, launches browser to the provider's
   documented OAuth/consent URL (no real external consent in tests;
   use a fixture-intercept URL).
4. Polls/callbacks for completion, supports cancel, and acks success.

## Design

### New types in native_setup.rs

```rust
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthMethodKind {
    ApiKey,
    Browser,
}

#[derive(Clone, Debug)]
pub struct AuthMethod {
    pub kind: AuthMethodKind,
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Dialog {
    None,
    Provider,
    ProviderId,
    BaseUrl,
    ApiKey,
    Model,
    AuthMethod,  // NEW
}

pub struct AuthMethodLoad {
    rx: Receiver<Result<Vec<AuthMethod>, String>>,
    task: JoinHandle<()>,
}
```

### Auth method selection

- `AuthMethodLoad::start(origin, auth, provider_id)` fetches
  `GET /api/providers/{provider_id}/auth-methods` (a new backend route
  exposing SUPPORTED auth methods per provider, not hardcoded).
- Returns a bounded list of `AuthMethod` structs (kind + label + desc).
- `poll()` returns the result.

### Browser launch

After user picks `Browser`:
- `AuthMethodLoad::start_browser(origin, auth, provider_id)` fetches
  `POST /api/providers/{provider_id}/auth/browser` which returns a
  `consent_url` + `redirect_uri` (loopback for callback interception).
- Returns `BrowserAuthFlow { consent_url, redirect_uri, poll_handle }`.

### Poll/cancel/ack

- `BrowserAuthPoll::poll()` does `GET /api/providers/{provider_id}/auth/browser/status`
  returns `Pending | Approved | Cancelled | Expired`.
- `BrowserAuthPoll::cancel()` does `DELETE /api/providers/{provider_id}/auth/browser`.

### Credential path

Actual credential persistence stays in the existing daemon path
(`save_provider_auth` / `save_api_key`). The auth method dialog only
selects the method and drives the browser flow; persistence is delegated
to the parent (`tui_entry.rs`) via the existing `/auth/{provider}` PUT.

## Backend routes needed (NOT implemented here - parent scope)

- `GET /api/providers/{id}/auth-methods` - returns supported auth methods
- `POST /api/providers/{id}/auth/browser` - initiates browser OAuth, returns consent_url
- `GET /api/providers/{id}/auth/browser/status` - poll status
- `DELETE /api/providers/{id}/auth/browser` - cancel

These are noted as required backend support. The `native_setup.rs` change
is pure client-side selection + driver state machine.

## Test plan

`tests/e2e/native_provider_browser_auth.py`:
- Disposable authenticated daemon (reuses existing fixture harness).
- Local mock HTTP provider sink that implements the auth-methods +
  browser-initiate + poll + cancel routes.
- Assert current `AuthMethodDialog` behavior:
  1. Open provider setup -> pick a provider that supports browser auth.
  2. The dialog lists ONLY backend-reported auth methods (not hardcoded).
  3. Pick "Browser" -> a fixture-intercept consent URL is returned
     (not a real external OAuth consent).
  4. Ack the callback via the loopback redirect with fixture code.
  5. Poll returns Approved -> dialog closes, model selection proceeds.
  6. Cancel mid-flow -> browser flow cancelled, auth state cleaned up.
- Use disposable HOME, no real credentials, no real browser.
- Do not weaken any existing semantic assertions in
  `tests/bootstrap/test_native_provider_auth_control.py`.

## Verification

- `cargo check` on the cli crate compiles.
- `cargo test -p opencode-rk-cli --lib native_setup` passes (new unit tests
  for AuthMethodLoad, browser poll/cancel/ack state machine).
- E2E test runs against built binary with mock provider sink.
