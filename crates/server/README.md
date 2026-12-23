# crates/server

noter server crate: accounts (argon2 + JWT), file sync API (push/pull/SSE),
edit-session locks (acquire/heartbeat/release, SSE `lock_changed`), disk
content store + PostgreSQL metadata index, GitHub OAuth, and the hosted
AI proxy. Full documentation (setup, environment variables, API wire
contract, deployment) lives in the root [README](../../README.md) under
"Server (crates/server)".

## Hosted AI proxy — environment variables

All optional; when unset, `/api/ai/chat` answers
`501 {error: "hosted ai not configured"}`.

| Variable | Default | Purpose |
|---|---|---|
| `NOTER_AI_PROVIDER` | unset | Upstream protocol: `openai` (OpenAI-compatible), `anthropic`, or `ollama`. Required to enable the endpoint |
| `NOTER_AI_BASE_URL` | provider default | Upstream endpoint override |
| `NOTER_AI_MODEL` | unset | Model name as known to the provider (required to enable the endpoint) |
| `NOTER_AI_API_KEY` | unset | The official instance's upstream API key (server-side only); not needed for `ollama` |
| `NOTER_AI_RATE_LIMIT` | `10` | Max requests per user per 60s fixed window; excess returns `429 {error}` |
| `NOTER_AI_MAX_TOKENS` | `1024` | Hard cap (and default) for a request's `max_tokens` |

Other protections: request body capped at 256 KB; `stream: true` is rejected
with `400` until streaming is implemented. The upstream client is reused from
`noter-ai` (`crates/ai`), so all three provider protocols share one
implementation with the BYOK path.

## Example (official instance with DeepSeek)

```pwsh
$env:NOTER_AI_PROVIDER='openai'
$env:NOTER_AI_BASE_URL='https://api.deepseek.com/v1'
$env:NOTER_AI_MODEL='deepseek-chat'
$env:NOTER_AI_API_KEY='<server-side-key>'
cargo run -p noter-server
```

## Tests

`cargo test -p noter-server` (needs the noter-pg container; see root README).
The AI tests (`tests/ai.rs`) mock the upstream with wiremock and inject the
hosted provider directly into `AppState::hosted_ai` (env vars cannot be set
per-test in a parallel test binary).
