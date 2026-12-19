# Catalog Protocol: Model Resolution, Provider Precedence, Auth Compatibility, Credential Forwarding

## Scope

Research-only analysis of upstream OpenCode V2 (revision `450e7b92412c780a7b5a75226bb8d49aaca24e22`).
This file is evidence and reference for the Rust port. No source/build/Git/DB/GUI/delegate changes.

## Runtime call path

1. `ModelResolver.layer` (`packages/core/src/model-resolver.ts`) resolves a catalog model into a runtime model.
2. Provider and model settings are merged via `Provider.mergeOverlay`.
3. For native `@opencode/ai/*` packages, `AISDKNative.rewrite` transforms credential and request fields.
4. For AI SDK packages (`aisdk:*`), `AISDK.init` loads the package and builds a `LanguageModelV3`.
5. Credential resolution: `Integration.connection.resolve` returns `Credential.Value` (key, oauth, or external).
6. Auth is forwarded through `Auth` definitions on each route (`packages/ai/src/route/auth.ts`).

## Provider precedence (model package resolution)

From `packages/core/src/model-resolver.ts:203-257`:

### Decision tree (resolveCatalogModel)

1. If `Provider.isAISDK(resolved.package)` (package starts with `aisdk:`):
   - Load via `dependencies.loadAISDK(model)` -- bypasses npm package loading.
   - Apply `nativeCredentialSettings` + `credential?.metadata` overlays.
   - Return the LanguageModelV3 directly.

2. Otherwise (native npm package):
   - Resolve specifier via `Provider.packageName(resolved.package)`.
   - `Provider.nativeSettings(configured)` strips core-only keys (`chunkTimeout`, `compaction`, `encoding`, `fetch`, `headerTimeout`, `timeout`, `transport`).
   - Load package via `Provider.loadPackage(specifier, npm)`.
   - Build settings: credential fields (`accessToken`, `apiKey`, `authToken`) are stripped from model settings when credential is present.
   - Call `module.model(resolved.modelID ?? resolved.id, settings)`.

### AISDK prefix handling

`Provider.aisdk("custom-sdk")` produces `aisdk:custom-sdk`.
`Provider.packageName` strips the `aisdk:` prefix (line 24-34).
`Provider.isAISDK` checks if value starts with `aisdk:`.

### Native package resolution (AISDKNative)

From `packages/core/src/aisdk-native.ts`:

- `AISDKNative.native(npm, context)` maps AI SDK packages to `@opencode/ai/providers/*` equivalents.
- HOSTS map: provider-specific overrides for known hosts (e.g., `deepseek` maps `@ai-sdk/openai-compatible` to `@opencode/ai/providers/deepseek`).
- PACKAGES map: direct AI SDK to native package mapping for standard providers.
- `AISDKNative.rewrite(target, context)` is called on write to providers and models via `Provider.transform` editor (provider.ts:398, provider.ts:426).

### Empty API key handling

From `model-resolver.ts:260-263`:

```typescript
function prepareRuntimeModel(model: RuntimeInfo) {
  if (model.settings?.apiKey !== "") return model
  return { ...model, settings: Struct.omit(model.settings, ["apiKey"]) }
}
```

Empty-string API keys are stripped before package loading. Non-empty keys pass through.

## Credential forwarding (nativeCredentialSettings)

From `model-resolver.ts:312-333`:

```typescript
const nativeCredentialSettings = (model, specifier, credential) => {
  if (!credential) return {}
  if (credential.type === "key") return { apiKey: credential.key }
  if (credential.type === "oauth") return tokenSettings(specifier, credential.access)
  // SigV4 ambient bearer token
  if (specifier.startsWith("@opencode/ai/providers/amazon-bedrock")) return { auth: "sigv4" }
  // Azure CLI token
  if (model.providerID === Provider.ID.azure) return tokenSettings(specifier, "azure-cli")
  return {}
}
```

### tokenSettings mapping

```typescript
const tokenSettings = (specifier, token) => {
  if (specifier === "@opencode/ai/providers/anthropic" || 
      specifier === "@opencode/ai/providers/anthropic-compatible")
    return { authToken: token }
  if (specifier === "@opencode/ai/providers/google-vertex" ||
      specifier.startsWith("@opencode/ai/providers/google-vertex/"))
    return { accessToken: token }
  return { apiKey: token }
}
```

### Credential metadata forwarding

From `model-resolver.ts:202, 209-210`:

```typescript
const configured = { ...resolved.settings, ...credential?.metadata }
// ...later:
...nativeCredentialSettings(resolved, resolved.package ?? "", credential),
...credential?.metadata,
```

Credential metadata is merged into provider settings. This is how OAuth tokens,
Azure CLI resources, and OpenCode org IDs are forwarded.

## Auth compatibility (usesAPIKeyAuth, hasConfiguredAuth)

From `model-resolver.ts:396-398, 438-482`:

### hasConfiguredAuth

Checks if model settings already contain an auth credential:
```typescript
function hasConfiguredAuth(model: RuntimeInfo) {
  return [model.settings?.apiKey, model.settings?.authToken, model.settings?.accessToken].some(
    (value) => typeof value === "string" && value !== ""
  )
}
```

### usesAPIKeyAuth

Explicit whitelist of package names that support API-key auth:
```typescript
function usesAPIKeyAuth(packageName: string | undefined) {
  const name = Provider.packageName(packageName)
  return [
    "@ai-sdk/openai", "@ai-sdk/anthropic", "@ai-sdk/cerebras",
    "@ai-sdk/deepinfra", "@ai-sdk/openai-compatible", "@ai-sdk/google",
    "@ai-sdk/groq", "@ai-sdk/mistral", "@ai-sdk/togetherai",
    "@ai-sdk/xai", "@openrouter/ai-sdk-provider", "@ai-sdk/azure",
    "@opencode/ai/providers/openai",
    "@opencode/ai/providers/openai/*",  // startsWith
    "@opencode/ai/providers/anthropic",
    "@opencode/ai/providers/anthropic-compatible",
    "@opencode/ai/providers/baseten",
    "@opencode/ai/providers/cerebras",
    "@opencode/ai/providers/cloudflare-ai-gateway",
    "@opencode/ai/providers/cloudflare-workers-ai",
    "@opencode/ai/providers/deepinfra",
    "@opencode/ai/providers/deepseek",
    "@opencode/ai/providers/fireworks",
    "@opencode/ai/providers/openai-compatible",
    "@opencode/ai/providers/google",
    "@opencode/ai/providers/google/interactions",
    "@opencode/ai/providers/groq",
    "@opencode/ai/providers/mistral",
    "@opencode/ai/providers/togetherai",
    "@opencode/ai/providers/vercel-ai-gateway",
    "@opencode/ai/providers/xai",
    "@opencode/ai/providers/openrouter",
    "@opencode/ai/providers/azure",
    "@opencode/ai/providers/azure/*",  // startsWith
  ].includes(name)
}
```

### Auth none for enabled providers without credentials

From `model-resolver.ts:393-399`:

```typescript
const runtime =
  provider?.activation === "enabled" &&
  credential === undefined &&
  !hasConfiguredAuth(runtimeInfo) &&
  usesAPIKeyAuth(runtimeInfo.package)
    ? LanguageModel.update(model, { route: model.route.with({ auth: Auth.none }) })
    : model
```

When a provider is explicitly enabled, has no credential, has no configured auth,
and uses API-key auth, the route's auth is set to `Auth.none` (no auth header).
This allows public/free tiers to work without credentials.

## Generic responses endpoint override

### From `packages/ai/src/route/endpoint.ts`:

```typescript
export interface Definition<Body, Request = LLMRequest> {
  readonly baseURL?: string
  readonly path: EndpointPart<Body, Request>
  readonly query?: Record<string, string>
}
```

- `baseURL` is per-route, set during provider configuration.
- `path` can be a static string or a function of `EndpointInput`.
- `Endpoint.merge(base, patch)` merges patches: `baseURL` from patch replaces base,
  `path` from patch replaces base, `query` is shallow-merged with patch winning.

### Provider configuration can override endpoint

From `provider.ts` schema and the catalog normalization in `models-dev.ts`:

- `models-dev.ts:113-152` `normalize()`: sets `baseURL` from `item.api` on the provider Info.
- `models-dev.ts:224-267` `modelInfo()`: sets `baseURL` from `model.provider?.api` per model.
- `Provider.mergeOverlay()` merges provider settings with model settings.

### OpenAI-compatible and Azure endpoint handling

From `aisdk-native.ts`:

- `@ai-sdk/openai-compatible` maps to `@opencode/ai/providers/openai-compatible` with
  `provider` setting preserving the provider ID.
- `@ai-sdk/azure` with `useCompletionUrls` or `shape: "completions"` maps to
  `@opencode/ai/providers/azure/chat`.
- Azure CLI auth: when `model.providerID === Provider.ID.azure`,
  `nativeCredentialSettings` returns `{ apiKey: "azure-cli" }`, and the Azure plugin
  replaces it with an Entra ID token via request hooks.

## Custom provider fallback

### From `models-dev.ts`:

When `model.provider?.npm` is specified per-model, it overrides the provider-level npm package.
When a model's resolved package differs from the provider's native package, the model-level
package is set explicitly (so it doesn't merge into other models).

### Provider-level package override

From `provider.ts:33-34`:
```typescript
if (value?.startsWith("@opencode-ai/ai/")) 
  return value.replace("@opencode-ai/", "@opencode/")
```

Legacy `@opencode-ai/` imports are migrated to `@opencode/`.

## Security: credential forwarding

Key security properties from the source:

1. **Credential fields stripped from model settings** (`model-resolver.ts:223-229`):
   When a credential is present, `accessToken`, `apiKey`, `authToken` are omitted
   from the settings object passed to the provider package. They are instead
   injected via credential metadata or nativeCredentialSettings.

2. **SigV4 ambient bearer tokens** (`model-resolver.ts:317`):
   For Bedrock with credentials, `{ auth: "sigv4" }` prevents ambient AWS bearer
   tokens from taking over. The native package uses the AWS default credential chain.

3. **Azure CLI delegation** (`model-resolver.ts:319-320`):
   Azure provider with OAuth credentials gets `{ apiKey: "azure-cli" }` which the
   Azure plugin replaces with a real Entra ID token via CLI invocation in request hooks.

4. **OAuth token expiry** (`integration.ts:732-737`):
   OAuth tokens are refreshed if expiring within 5 minutes.
```
