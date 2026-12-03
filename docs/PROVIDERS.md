# PROVIDERS: model providers, validated against official docs

> Part of the kishi docs ([PROJECT.md](PROJECT.md), [PLAN.md](PLAN.md), [TODO.md](TODO.md),
> [HANDOFF.md](HANDOFF.md)). Every fact below was checked against the provider's **official**
> documentation, or by probing the live endpoint, on **2026-12-01**. Sources are listed
> per provider.
>
> **Rule for anyone adding or changing a provider:** validate against the official docs
> first, record the source URL and date here, and re-check when a request fails in an
> unexpected way. APIs drift: OpenCode Go's endpoint already moved once, and mu still uses
> the old path. mu's source (`~/code/mu/packages/ai/src/providers/`,
> `packages/sdk/src/auth.ts`) is a useful *working reference* for wire details. It is
> **not** an authority, and kishi does not depend on it.

---

## 1. Wire formats

kishi implements **three** wire formats natively in Rust. Every provider is one of these
plus a base URL, an auth method and a few quirks.

| Format | Used by | Spec |
|---|---|---|
| **Anthropic Messages** | Anthropic | §2 |
| **OpenAI Responses** | OpenAI (API key), ChatGPT plan | §3 |
| **OpenAI Chat Completions** | OpenCode Go, Gemini, Inception, OpenRouter and other OpenAI-compatible providers, custom endpoints added in settings, local servers | §4 |

Gemini's native format is **not** needed: Google's official OpenAI-compatible endpoint
supports streaming, tools and `reasoning_effort` (§7).

---

## 2. Anthropic Messages

**Source:** Anthropic's official API reference, read through the `claude-api` skill
(cached 2026-11-03, current API version `2026-10-21`).

- **Request:** `POST https://api.anthropic.com/v1/messages`
- **Headers:** `x-api-key: $ANTHROPIC_API_KEY`, `anthropic-version: 2026-10-21`,
  `content-type: application/json`.
- **Body:**
  - `model`, `max_tokens` (≈16000 for streaming), `stream: true`
  - `system`: an array of text blocks; put `cache_control: {"type":"ephemeral"}` on the
    last block so the static teaching prompt is cached
  - `messages`
  - `tools`: `[{name, description, input_schema, strict: true}]`, where the schema has
    `additionalProperties: false` and every property in `required`
- **Reasoning:** `output_config: {"effort": "low"|"medium"|"high"|"xhigh"|"max"}`. **Omit
  `thinking`.** Current models run adaptive thinking by default, and `budget_tokens`,
  `{type:"disabled"}` or `{type:"enabled"}` return 400 on several current models. Don't
  send `temperature`/`top_p`/`top_k`; they 400 on API version `2026-10-21`.
- **Tool choice:** `auto` only. Forced `tool_choice` (`any`/`tool`) returns 400 on
  current models.
- **SSE events:**
  - `message_start`
  - `content_block_start`: block type `text`, `tool_use {id, name}` or `thinking`
  - `content_block_delta`: `text_delta`, `input_json_delta {partial_json}`,
    `thinking_delta`, `signature_delta`
  - `content_block_stop`
  - `message_delta`: `stop_reason`, `usage`
  - `message_stop`, `ping`, `error`
- **Stop reasons:**
  - `end_turn`: done
  - `tool_use`: run the tools
  - `max_tokens`: truncated
  - `refusal`: show one muted line; `stop_details` has the category
- **Tool loop:**
  - Append the **entire** assistant `content`, including `thinking` blocks with their
    signatures, **unchanged**. History must be append-only (preserved thinking).
  - Then send one `user` message containing **all** `tool_result` blocks:
    `{type:"tool_result", tool_use_id, content, is_error?}`.
  - Parse tool input JSON with a real JSON parser, never string matching.
- **Models:** `GET /v1/models` (paginated: `has_more`, `last_id`, `after_id`). Fields:
  `id`, `display_name`, `max_input_tokens`, `max_tokens`, `capabilities`.

## 3. OpenAI Responses (API key, and the ChatGPT plan)

**Sources:**
- function calling: https://developers.openai.com/api/docs/guides/function-calling
- API reference: https://developers.openai.com/api/reference/resources/responses
- streaming: https://developers.openai.com/api/docs/guides/streaming-responses

**Wire format:**
- **Request:** `POST {base}/responses`, `Authorization: Bearer …`, `stream: true`,
  `instructions` (the system prompt), `input` (items).
- **Tools:** `[{type:"function", name, description, parameters, strict}]`. Strict mode
  needs `additionalProperties:false` and every property in `required`.
- **Input items:**
  - messages: `{type:"message", role, content}`
  - calls, sent back as received: `{type:"function_call", call_id, name, arguments}`
  - results: `{type:"function_call_output", call_id, output}`
- **Streaming events:**
  - `response.created`
  - `response.output_text.delta` (`delta`)
  - `response.output_item.added`: a `function_call` item with `name`, `call_id` and empty
    `arguments`
  - `response.function_call_arguments.delta` (`delta`)
  - `response.function_call_arguments.done` (the full `arguments`)
  - `response.output_item.done`
  - `response.completed`
  - `response.failed` (`error {code, message}`)
  - `response.incomplete` (`incomplete_details.reason`)
  - `error`
- **Success:** only `response.completed` counts. Handle `failed`, `incomplete` and an
  interrupted stream separately.
- **Reasoning:** `reasoning: {effort}`.
  - Verified live on the ChatGPT path (2026-12-01): `reasoning: {effort}` with
    `none|minimal|low|medium|high|xhigh|max` (not every model supports every value).
  - **Per model (ChatGPT `/models`):** `supported_reasoning_levels: [{effort, description}]`
    and `default_reasoning_level`. On 2026-12-01 the gpt-6 family lists `low…max` (the sol
    models also `ultra`, Codex's "automatic task delegation", which kishi drops), and
    rejects `minimal` (400 "Unsupported value"). kishi keeps the list per model and
    settings offers those levels.
  - Assistant `phase` (`commentary`/`final_answer`) must be preserved on resent assistant
    messages for newer models.

### 3a. OpenAI (API key)
- Base `https://api.openai.com/v1`; key `OPENAI_API_KEY`.
- Models: `GET /v1/models` → `data[].id`.

### 3b. ChatGPT plan ("Sign in with ChatGPT", the official open-source token-sharing flow)

**Sources:**
- https://help.openai.com/en/articles/20001542-using-your-chatgpt-plan-in-other-apps-and-sites
- https://developers.openai.com/siwc
- https://developers.openai.com/siwc/token-sharing-open-source/sign-in
- …/models-and-inference
- …/profiles-and-sessions
- …/token-reference
- …/preview-limitations
- https://learn.chatgpt.com/docs/auth

**Eligibility:**
- ChatGPT **Go, Plus, Pro or Business** plans can let apps use the plan. Business also
  depends on admin settings ("Use ChatGPT plan" set to Allowed).
- Per-app weekly caps are a share of the plan's usage, not a separate pool.
- "Supported open-source tools remain available to all ChatGPT users."
- This is a **preview**.

**Sign-in (OAuth 2 + PKCE S256, loopback redirect):**
- Authorize: `https://auth.openai.com/api/accounts/authorize`
- Token: `https://auth.openai.com/api/accounts/oauth/token`
- **First sign-in** uses `client_id=dynamic_agent_client` and `agent_name_hint=kishi`. The
  callback returns an **issued** client ID (`oaiapp_…`). **Save it per ChatGPT account**
  and use it for the token exchange, refreshes, revocation and later sign-ins. No client
  secret is needed.
- **Parameters:**
  - `response_type=code`
  - `redirect_uri=http://127.0.0.1:<port>/auth/callback`. Use **`127.0.0.1`, never
    `localhost`**; only the port may vary; 1455 is conventional.
  - `scope=openid profile email offline_access resource.invoke chatgpt.tokens.use.direct`
  - `resource=https://api.openai.com/v1`
  - fresh `state` and `nonce`
  - `code_challenge_method=S256`, `code_challenge`
  - `ext_agent_host_id`: required, distinct per host. Generate once per machine and store
    it.
  - `id_token_hint` / `login_hint` on re-authorization
- **Code exchange:** form-encoded `grant_type=authorization_code` with `client_id`
  (issued), `code`, `code_verifier`, the same `redirect_uri` and the same `resource`. On
  `invalid_grant`, restart authorization.
- **Callback** (`/auth/callback`): `code`, `state`, `scope` (granted, space-separated) and,
  on a new registration, `client_id` (the issued `oaiapp_…` id; may be absent on
  re-authorization). Errors arrive as `error=access_denied` (+ `error_description`).
  `agent_name_hint` is sent only on the first (dynamic) registration.
- **`ext_agent_host_id` format:** not specified; the docs' example credential uses a
  `urn:uuid:<uuid>` value, which kishi generates once per machine.
- **Identity:** the validated ID token's `sub`. Verify the **signature** against the JWKS
  (`jwks_uri` from the OpenID configuration; RS256), then `iss=https://auth.openai.com`,
  `aud` = the issued client ID, `exp`, and `nonce`. **A valid ID token alone doesn't
  authorize plan use:** the granted `scope` must include `chatgpt.tokens.use.direct`.
- **Token response fields:** `access_token`, `refresh_token`, `id_token`, `token_type`,
  `expires_in`, `scope`, `earliest_refresh_at`. Refreshes must be serialized (rotation).
- **Revocation** success is an empty 200, also for an already-invalid token; retry
  network errors/5xx with backoff.
- *Re-checked 2026-12-01* against …/sign-in, …/token-reference, …/profiles-and-sessions,
  …/preview-limitations, …/models-and-inference (the sign-in and models pages were only
  partly read verbatim; the rest from a summary).

**Tokens:**
- The access token lasts 1 h (`expires_in: 3600`); the refresh token lasts 30 days and
  **rotates** on every refresh.
- **Refresh:** `POST` (form-encoded) to the token URL with `grant_type=refresh_token`, the
  issued `client_id`, `refresh_token` and `resource=https://api.openai.com/v1`; omit
  `scope`. Replace the access token, expiry, scopes and the rotating refresh token
  together.
- **kishi refreshes on demand at request time,** never in the background.

**Sign-out:**
- Revoke at the `revocation_endpoint` from
  `https://auth.openai.com/.well-known/openid-configuration`: form-encoded `token=<refresh
  token>`, `token_type_hint=refresh_token` and the issued `client_id`. An empty 200 means
  success. Then clear local tokens.
- If revocation can't be confirmed, say so; the user can disconnect the app in ChatGPT
  Settings.

**Inference:**
- `POST https://api.openai.com/v1/responses` with `Authorization: Bearer <access token>`.
  **Do not use ChatGPT's `backend-api`** (`chatgpt.com/backend-api/codex`, which mu and
  older tools use). The docs say not to.
- `store: false` and `stream: true` are **required**.
- **Rejected parameters** (preview-limitations, 2026-12-01): `background`, `conversation`,
  `max_output_tokens`, `max_tool_calls`, `metadata`, `moderation`, `multi_agent`, `prompt`,
  `prompt_cache_retention`, `safety_identifier`, `temperature`, `top_logprobs`, `top_p`,
  `truncation`, `user`, `previous_response_id` (send the full history in `input`), and
  explicit `{type:"message", role:"system"}` items. Use `instructions`. `input` must be an
  array. No extra headers are documented (only `Authorization` and `Content-Type`).
- **`reasoning.effort` is accepted** (verified live 2026-12-01 with `gpt-6.1-sol`): `low`
  worked; an invalid value returns 400 listing the supported values `none`, `minimal`,
  `low`, `medium`, `high`, `xhigh`, `max`.
- **Live check (2026-12-01):** sign-in with dynamic registration returned an issued
  `client_id` on the callback; the ID token verified against the JWKS; the granted scope
  included `chatgpt.tokens.use.direct`. `GET /v1/models` returned 10 `visibility=="list"`
  models (e.g. `gpt-6.1-sol`, `gpt-6.2-astra`). Streaming asks with and without tools
  worked, including a `propose_replacement` call.
- Function tools are supported.
- Usage-limit errors can arrive mid-stream as `response.failed`, with code
  `subscription_sharing_usage_limit_exceeded` or `subscription_sharing_usage_unavailable`.
  Show one line telling the user the plan's limit is reached.

**Models:** `GET https://api.openai.com/v1/models` with the bearer token. The response has
`models[]`, each with `slug`, `display_name` and `visibility`. Show entries with
`visibility == "list"`: `display_name` in the UI, `slug` as `model`. Refresh the list when
the account changes.

**Storage:** treat tokens like a password. Store them in the system keyring (Secret
Service) when available; otherwise in a 0600 file.

## 4. OpenAI Chat Completions (the "OpenAI-compatible" format)

**Source:** https://developers.openai.com/api/reference/resources/chat

- **Request:** `POST {base}/chat/completions`, `Authorization: Bearer …`.
- **Body:**
  - `model`
  - `messages`, with roles `system`/`developer`/`user`/`assistant`/`tool`. Assistant
    `tool_calls`: `[{id, type:"function", function:{name, arguments}}]`. Tool results:
    `{role:"tool", tool_call_id, content}`.
  - `tools: [{type:"function", function:{name, description, parameters, strict}}]`
  - `stream: true`, `stream_options: {include_usage: true}`
- **`reasoning_effort`:** `none|minimal|low|medium|high|xhigh|max`; not every model
  supports every value.
- **`max_completion_tokens`:** omit by default; providers differ.
- **Stream:**
  - chunks are `object: "chat.completion.chunk"`
  - text: `choices[].delta.content`
  - tool calls: `choices[].delta.tool_calls[]` with `index`, `id`, `type` and `function
    {name, arguments}`; arguments arrive in pieces, concatenated by `index`
  - `finish_reason`: `stop|length|tool_calls|content_filter`
  - with `include_usage`, a final usage chunk has empty `choices`
  - the stream ends with `data: [DONE]`
- The tool-call delta fields weren't shown in the fetched reference section. They match
  mu's working implementation (`packages/ai/src/providers/openai-completions.ts`).
  **Confirm them with a recorded live stream in M1.**

## 5. OpenCode Go

**Sources:** https://opencode.ai/docs/go/ (official), plus live probes of the endpoints.

- **What it is:** a subscription for open coding models.
  - Go $10/month; Go Plus $40/month; Go Teams $20/member/month
  - limits: 5-hour = 20% and weekly = 50% of the monthly allowance
  - optional Extra Usage
- **Base:** `https://opencode.ai/inference/go`. (mu's `https://opencode.ai/zen/go/v1` is
  outdated; don't use it.)
- **Auth:**
  - `Authorization: Bearer $OPENCODE_API_KEY`
  - **`x-opencode-session: <stable id per conversation>` is required.** Without it the
    API returns `400 MissingSessionID` (probed). kishi sends one fresh ID per popup.
  - Send kishi's own User-Agent (`kishi/<version>`), not a generic HTTP-library name (the
    docs ask for this).
  - `401` means a missing or invalid key; `403` means the key isn't covered by a plan.
- **Endpoints** (probed; all exist):
  - `/v1/chat/completions`
  - `/v1/responses`
  - `/v1/messages`
  - `/v1/models`: public; keep entries with `"type": "chat"` (others are `decision` or
    `embedding`)
- **Format:** the docs say every text model "also works through the other APIs". kishi
  uses **Chat Completions for all OpenCode Go models**.
- **Models (live, 2026-12-01):** 27 chat models, e.g. `glm-5.3`, `kimi-k3`,
  `deepseek-v4-pro`, `qwen4-max`, `minimax-m3`, `gpt-6-luna`, `claude-haiku-5-5`,
  `gemini-4-argon`. Always read the live list; it changes often.

## 6. OpenRouter and other OpenAI-compatible providers

These use §4.

**Custom endpoints from settings (decided 2026-12-01).** The user can add any
OpenAI-compatible provider without code or config editing: settings → `Add
OpenAI-compatible endpoint` → name, base URL, key (PLAN.md §4). kishi treats it as a
plain §4 provider:
- `Authorization: Bearer <key>` (no header when the key is empty, for local servers)
- models from `GET {base}/models` (`data[].id`); if that fails, the user types a model id
- no provider-specific quirks; `reasoning_effort` is offered but only sent when the user
  picks a level
- a request error shows the provider's own error message in one line, so a wrong base
  URL or key is obvious

Because this needs only the standard §4 behaviour, it is the easy path for adding
several providers. A provider becomes a *built-in* (listed without being added) only
after it is validated against its official docs. Until then, the user can add it as a
custom provider.

**Validation, 2026-12-01** (official docs only; pages read are listed per row). kishi
sends `strict` and `stream_options` only where the docs document them; usage numbers
aren't used by kishi, so leaving `stream_options` out costs nothing.

| id | Verdict | Base URL (documented) | Auth / env | Models | Reasoning param (levels) | kishi quirks |
|---|---|---|---|---|---|---|
| `openrouter` | ✅ built-in | `https://openrouter.ai/api/v1` | Bearer, `OPENROUTER_API_KEY` | `GET /models` → `data[].id` | **nested** `reasoning: {effort}`: `none minimal low medium high xhigh max` | effort sent as `reasoning.effort`; no `stream_options` |
| `groq` | ✅ built-in | `https://api.groq.com/openai/v1` | Bearer, `GROQ_API_KEY` | `GET /models` → `data[].id` | `reasoning_effort` (`none low medium high`, per model) | no `stream_options`; `store`/`metadata`/`logprobs` unsupported (never sent) |
| `deepseek` | ✅ built-in | `https://api.deepseek.com` (no `/v1`) | Bearer, `DEEPSEEK_API_KEY` | `GET /models` → `data[].id` | `reasoning_effort` `none low high max` | **no `strict`** (beta-only, needs the `/beta` base) |
| `mistral` | ✅ built-in | `https://api.mistral.ai/v1` | Bearer, `MISTRAL_API_KEY` | `GET /models` → `data[].id` | `reasoning_effort` `none minimal low medium high xhigh max` | no `stream_options` |
| `cerebras` | ✅ built-in | `https://api.cerebras.ai/v1` | Bearer, `CEREBRAS_API_KEY` | `GET /models` → `data[].id` | `reasoning_effort` (per model: `none low medium high max`) | no `stream_options` |
| `moonshot` | ✅ built-in | `https://api.moonshot.ai/v1` | Bearer, `MOONSHOT_API_KEY` | `GET /models` → `data[].id` | `reasoning_effort` `low high max` (K3) | no `strict` (not documented) |
| `ollama` | ✅ built-in (local) | `http://127.0.0.1:11434/v1` | none (key ignored) | `GET /v1/models` | `reasoning_effort` (model-defined) | no `strict`; no auth header |
| `lmstudio` | ✅ built-in (local) | `http://127.0.0.1:1234/v1` | none | `GET /v1/models` | not documented (none offered) | no `strict`, no `stream_options` |
| `xai` | ❌ custom only | — | — | — | — | The docs read document only `/v1/responses`; chat completions and models weren't found |
| `zai` | ❌ custom only | `https://api.z.ai/api/coding/paas/v4` | Bearer | **no `/models` documented** | `thinking` + `reasoning_effort` | Usable as custom with typed model ids |
| `llama-cpp` | ❌ custom only | default port is **9931** (not 8080) | `--api-key` | — | server flags | The chat-completions section of the README couldn't be read |

Sources (read 2026-12-01): openrouter.ai/docs/api-reference/overview,
openrouter.ai/docs/api/api-reference/models/list-all-models-and-their-properties.md,
openrouter.ai/docs/guides/best-practices/reasoning-tokens.md; console.groq.com/docs/openai,
console.groq.com/docs/api-reference; api-docs.deepseek.com,
api-docs.deepseek.com/api/create-chat-completion/, api-docs.deepseek.com/api/list-models/;
docs.mistral.ai/api/endpoint/chat, docs.mistral.ai/api/endpoint/models;
docs.grok.com/docs/api-reference; inference-docs.cerebras.ai/api-reference/chat-completions,
…/models; platform.kimi.ai/docs/api/chat.md, …/overview.md, …/list-models.md;
docs.z.ai/api-reference/llm/chat-completion, docs.z.ai/devpack/quick-start.md;
docs.ollama.com/api/openai-compatibility; lmstudio.ai/docs/developer/openai-compat (+
/chat-completions, /models, /tools); github.com/ggml-org/llama.cpp tools/server/README.md.
Some pages were long and partly read from a summary (Mistral, Groq models).

Providers with account sign-ins in mu (GitHub Copilot, Kimi Code, xAI OAuth) are **out of
scope for v1**. They depend on unofficial client identities.

## 7. Google Gemini (through its OpenAI-compatible endpoint)

**Source:** https://aistudio.google.com/docs/openai

- **Base:** `https://generativelanguage.googleapis.com/v1beta/openai/`
- **Auth:** `Authorization: Bearer $GEMINI_API_KEY`
- **Supported:** streaming, function calling (`tools`), and `reasoning_effort`
  (`minimal`/`low`/`medium`/`high`, `xhigh` on some Gemini 4 models). `none` disables
  thinking only on 2.5 models.
- **Models:** `GET …/openai/models`.
- The OpenAI library support is labelled beta by Google.

## 8. Inception (Mercury models)

**Sources** (all read 2026-12-01):
- https://docs.inceptionlabs.ai/ (overview, OpenAI compatibility, wind-down notice)
- https://docs.inceptionlabs.ai/get-started/authentication.md
- https://docs.inceptionlabs.ai/get-started/models.md
- https://docs.inceptionlabs.ai/api-reference/chat/create-a-chat-completion.md (embedded OpenAPI)
- https://docs.inceptionlabs.ai/api-reference/models/list-available-models.md
- https://docs.inceptionlabs.ai/capabilities/streaming.md
- https://docs.inceptionlabs.ai/capabilities/tool-use.md
- https://docs.inceptionlabs.ai/capabilities/reasoning-efforts.md
- https://docs.inceptionlabs.ai/get-started/rate-limits.md
- https://docs.inceptionlabs.ai/resources/error-codes.md
- https://docs.inceptionlabs.ai/resources/faq.md

> **⚠ The API shuts down.** The docs say: "The Mercury API is winding down. It remains
> fully available through December 28, 2026; after that date you will no longer have
> access to the service". kishi ships it as a built-in for now (it is the user's API key
> for live testing during v1). **After 2026-12-28, remove the built-in** and note it here.

- **Base:** `https://api.inceptionlabs.ai/v1`; chat at `POST /v1/chat/completions`.
  OpenAI Chat Completions compatible (§4) "with extensions for diffusion-specific
  features". No Responses or Anthropic Messages endpoint is documented.
- **Auth:** `Authorization: Bearer $INCEPTION_API_KEY`. Keys from
  https://platform.inceptionlabs.ai/dashboard/api-keys.
- **Chat models:**

  | id | Context | Max output | Tools | `reasoning_effort` |
  |---|---|---|---|---|
  | `mercury-3` | 1,000,000 | 131,072 | yes | `instant` `low` `medium` `high` |
  | `mercury-2.5` | 260,000 | 65,536 | yes | same |
  | `mercury-2` | 128,000 | 50,000 | yes | same |

  Text input only. `mercury-edit-2` (FIM/edit endpoints) and `mercury-decide` are not
  chat models; filter them out of the list.
- **Reasoning:** `reasoning_effort` ∈ `instant|low|medium|high`. Note these are **not**
  the generic §4 values (`instant` is Inception-only; `none`/`minimal`/`xhigh`/`max`
  aren't accepted), so settings must show Inception's own levels. When omitted, the
  reasoning page says `mercury-3` defaults to `low` and the others to `medium`; the
  OpenAPI schema says `medium`. Unresolved; doesn't matter, since `default` sends nothing.
- **Streaming:** `stream: true`, `chat.completion.chunk` objects, `data: [DONE]` at the
  end. `stream_options.include_usage` is supported (a final chunk with empty `choices`).
  **Do not send `diffusing: true`:** in that mode every chunk carries the *whole* text so
  far instead of a delta, which breaks the §4 parser. Leave it at its default (`false`).
  `realtime` (lower time to first token) is optional; not used.
- **Tools:** standard `tools: [{type:"function", function:{name, description,
  parameters, strict}}]`; `tool_choice` `auto|required|none|{…}`. Several tool calls can
  come in one response. There is no `parallel_tool_calls` parameter; don't send it.
  Streamed tool-call deltas: `id`/`type` only in the first chunk per `index`;
  `arguments` arrive chunk by chunk and may be `null` (treat `null` as empty).
- **Sampling:** only `temperature` (0.5–1.0) and `stop`. Don't send `seed`, `top_p`,
  penalties, `n`, `logprobs`, `logit_bias`. Use `max_completion_tokens` if a limit is
  ever needed (`max_tokens` is deprecated).
- **Models list:** `GET /v1/models` (auth required) → `data[]` with `id`, `name` (e.g.
  "Inception: Mercury 3"), `context_length`, `max_output_length`, `supported_features`
  (e.g. `tools`), `supported_endpoints` (keep entries containing `chat.completions`).
- **Errors:** `{"error": {"message", "type", "param", "code"}}`. 401
  `invalid_api_key`; 402 account inactive; 404 `model_not_found`; 400
  `context_length_exceeded`; 429 `rate_limit_error`; 503 engine overloaded. Retry 429 and
  503 with backoff. No `Retry-After` header is documented.
- **Rate limits (per minute):** free 1,000 requests / 1M input / 100k output tokens.
- **Price:** `mercury-3` $0.10 input / $0.35 output per million tokens (launch promo).
- **Confirmed live (2026-12-01, `agent/tests/fixtures/chat/inception_live_tool.sse`):**
  - Tool-call deltas: the first chunk per `index` has `id`, `type` and `function.name`
    plus the start of `arguments`; later chunks repeat `type` but send `id: null` and
    `name: null`. Two parallel calls arrive as `index` 0 and 1, one after the other.
    Content chunks carry `tool_calls: null`. Every chunk has a top-level
    `reasoning_summary` (null here). The last chunk has an empty `delta` and
    `finish_reason: "tool_calls"`; there is no usage chunk.
  - `reasoning_effort`: `instant|low|medium|high` work on `mercury-3`, `mercury-2.5` and
    `mercury-2`. An unknown value is a 400 whose `error.message` is a **list**
    (`[{type:"value_error", msg:"…must be one of: 'instant', 'low', 'medium', 'high'"}]`).
    `none`, `minimal` and `xhigh` were accepted on `mercury-3` without an error (probably
    mapped); kishi offers only the four documented levels.
  - A custom endpoint at the base URL lists 4 models (the generic path keeps
    `mercury-decide`; the built-in filters it out) and answers.
