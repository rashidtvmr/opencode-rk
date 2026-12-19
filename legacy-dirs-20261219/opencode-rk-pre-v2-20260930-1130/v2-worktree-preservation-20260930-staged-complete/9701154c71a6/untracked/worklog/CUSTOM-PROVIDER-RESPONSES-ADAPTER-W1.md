# CUSTOM-PROVIDER-RESPONSES-ADAPTER-W1

Status: in-progress
Session: ses_subagent_custom_prov_resp
Route: 9router/vyce-deepseek-v4.1-free-combined

## Claim and scope
- Task: Implement custom provider Responses API adapter on `crates/providers/src/responses.rs`
- Owned file: `crates/providers/src/responses.rs` only
- No edits to server, CLI, frozen tests, or catalog crate

## Source Evidence (current code)
- `crates/providers/src/responses.rs:447-454`: `OpenAiResponsesClient` struct: `http`, `base_url`, `api_key`, `max_output_tokens`
- `crates/providers/src/responses.rs:457-483`: `from_env()` -> `from_env_for("openai")`; `from_env_for` builds client from `ProviderConfig::from_env`, validates, rejects blank credentials, disables redirects, applies timeout
- `crates/providers/src/responses.rs:485-515`: `create()` posts to `{base_url}/responses` with bearer auth
- `crates/providers/src/responses.rs:528-571`: `stream_with_tools()` posts to `{base_url}/responses` with bearer auth
- `crates/providers/src/config.rs:84-151`: `ProviderConfig::from_env` reads `{PROVIDER_ID}_BASE_URL`, `{PROVIDER_ID}_API_KEY_ENV`, `get_api_key` reads single env var
- `crates/contracts/src/lib.rs:17`: `MAX_INLINE_PAYLOAD_BYTES: usize = 64 * 1024`
- `crates/contracts/src/lib.rs:24`: `MAX_REASONING_SUMMARY_BYTES: usize = 8 * 1024`

## Observable Contract
1. Configurable base URL resolves to exact `/responses` endpoint
2. First nonempty credential from ordered env names (fallback works)
3. Bounded custom headers applied; Authorization/Content-Type/reserved headers cannot override
4. Arbitrary bounded custom JSON body fields merged; model/input/reasoning/stream/protocol fields remain authoritative
5. Wire model ID transmitted
6. Redirect denied
7. Secret absent from errors/debug
8. Unsupported scheme/endpoint/package selector fails closed
9. Loopback HTTP allowed for fixture; non-loopback requires HTTPS
10. Bounds for env/header/body/base URL

## Resource Bounds
- Max custom headers: 16
- Max custom header name length: 256 bytes
- Max custom header value length: 8192 bytes
- Max custom body fields: 32
- Max custom body value size: 16384 bytes (serialized)
- Max base URL length: 2048 bytes
- Max ordered credential env names: 16

## Decisions
- Adding `CustomProviderOptions` struct with builder pattern (additive, no existing API change)
- `from_options` constructor on `OpenAiResponsesClient` takes `CustomProviderOptions`
- Headers stored as `Vec<(String, String)>` for deterministic ordering
- Custom body fields stored as `HashMap<String, Value>`
- Loopback detection via URL host check (127.0.0.1, localhost, ::1)
- Debug impl for OpenAiResponsesClient redacts api_key

## Tests
- RED tests written in `responses.rs` source-local test module: `custom_adapter_tests`
- Frozen hash recorded after RED compiles and fails
