# OpenCode Go in haest

Status: checked against the OpenCode V2 docs and the live Go endpoint on
2026-12-05. haest at `0.11.1` (`6475e899`).

## Verdict

- **OpenCode Go is not OpenCode-only.** The docs say it is "designed for
  OpenCode and other coding agents", and it publishes OpenAI Chat Completions,
  OpenAI Responses, Anthropic Messages and Gemini endpoints for third-party
  harnesses. Hermes, Claude Code, Codex, ZCode, Pi, jcode, OpenClaw, Kilo Code
  CLI and MiMo Code are already validated; Raycast has a setup page.
- **haest can use it through `providers.json`**, but Go requires a
  `x-opencode-session` header on every text request and haest does not send
  one. Without it Go answers `400 MissingSessionID`. Today the workaround is a
  static header in `providers.json`; the correct fix is a small `sessionHeader`
  patch in haest-providers.
- **Everything else fits haest's existing Chat Completions provider**: tools,
  streaming, images, reasoning text, token usage, and `usage.cost` (which Go
  reports as `0` inside the subscription).

The practical answer: yes, with one caveat. Create a Console personal API key,
add one `providers.json` entry, and either accept the static-header stopgap or
land the patch described below.

## What Go is

| Plan | Price | Included usage |
|---|---|---|
| Go | $10/month | Lower-cost access to the models below |
| Go Plus | $40/month | Higher monthly limits on the same models |
| Go Teams | $20/member/month, 2-member minimum | Each member gets their own limits |

- One shared allowance across the models you use. The 5-hour limit is 20% of
  the monthly allowance, the weekly limit is 50%, and the monthly allowance
  resets with the paid period.
- Each model has its own monthly dollar limit. `$15` on a `$15`-limit model is
  100% of that model's allowance; `$6` on a `$60` model is 10%. The live
  `go.monthly_usage` field on the models endpoint has the numbers.
- Go models only. Free-tier chat models are available from inside OpenCode
  only and return `403` to every other client, even with a Console key.
- The key is a **Console personal API key** (`oc_sk_...`) or, on Go and Go
  Plus, a service-account key. OpenCode's `/connect` OAuth login is not
  reusable by haest; create a key under Console -> Account -> Personal API
  keys. Go Teams covers members' personal keys, not service accounts.
- Extra Usage can fall back to Console credit after the limits. Go Teams has it
  on by default.

Base URLs:

| Plan | Base URL |
|---|---|
| Pay-as-you-go | `https://opencode.ai/inference` |
| Go | `https://opencode.ai/inference/go` |

Paths under the Go base:

| API | Path |
|---|---|
| OpenAI Chat Completions | `/openai/v1/chat/completions` |
| OpenAI Responses | `/openai/v1/responses` |
| Anthropic Messages | `/anthropic/v1/messages` |
| Gemini | `/google/v1beta/models/<model>:generateContent` |

haest has Chat Completions (`type: "openai"`) and Messages
(`type: "anthropic"`). Both are enough; Go translates any text model to the
API the client speaks.

## Route A: Chat Completions (recommended)

This is the route that gives haest usage and cost back. haest always sends
`stream_options.include_usage`, and its Chat Completions parser reads
`usage.cost`, which Go sets to `0` for usage inside the subscription. Each Go
response also carries `opencode.allowance` (the dollars the request counted
toward the limit) and `opencode.billing_source` (`go` or `go-plus`); haest
ignores both today, so the allowance meter lives in `/v1/usage` or Console.

`~/.config/haest/providers.json`:

```json
{
  "opencode-go": {
    "type": "openai",
    "baseURL": "https://opencode.ai/inference/go/openai/v1",
    "apiKeyEnv": "OPENCODE_API_KEY",
    "headers": {
      "User-Agent": "haest/0.11",
      "x-opencode-session": "haest-local"
    }
  }
}
```

The `x-opencode-session` line is the stopgap described below. Delete it after
the `sessionHeader` patch.

Give haest the key. `apiKeyEnv` makes haest ask for `HAEST_OPENCODE_API_KEY`
first, then `OPENCODE_API_KEY`, and it also honors
`HAEST_OPENCODE_API_KEY_COMMAND` / `OPENCODE_API_KEY_COMMAND`:

```sh
export OPENCODE_API_KEY=oc_sk_...
# or keep it out of the environment:
export HAEST_OPENCODE_API_KEY_COMMAND='pass show opencode'
```

Run:

```sh
haest -m opencode-go:kimi-k3 -p "say hi"
haest -m opencode-go:glm-5.3 --tools all -w real -p "what is this project?"
```

Or make it the default in `~/.config/haest/config.toml`:

```toml
model = "opencode-go:kimi-k3"
context_window = 1048576
```

`context_window` matters because haest's catalog has no row for
`opencode-go:<model>`. Without the setting haest falls back to 200K and
compacts a 1M-token model at 160K. Pick the window of the model you actually
run. `haest models` lists only the built-in catalog, so it will not show Go
models; the model specs still resolve.

### Reasoning effort

`reasoningEffort` is per provider entry, not per model, and haest fits the
level against that one list. Go models accept different levels (see the table
below), so a union list can send a level the current model rejects.

Safe default: omit `reasoningEffort` and let each model use its own default.
If you want `-e`, use one entry per model family with that model's exact
levels:

```json
{
  "opencode-go-kimi": {
    "type": "openai",
    "baseURL": "https://opencode.ai/inference/go/openai/v1",
    "apiKeyEnv": "OPENCODE_API_KEY",
    "headers": { "User-Agent": "haest/0.11", "x-opencode-session": "haest-local" },
    "reasoningEffort": { "efforts": ["max"], "mandatory": true }
  },
  "opencode-go-glm": {
    "type": "openai",
    "baseURL": "https://opencode.ai/inference/go/openai/v1",
    "apiKeyEnv": "OPENCODE_API_KEY",
    "headers": { "User-Agent": "haest/0.11", "x-opencode-session": "haest-local" },
    "reasoningEffort": { "efforts": ["low", "high", "max"], "mandatory": true }
  }
}
```

Then `haest -m opencode-go-glm:glm-5.3 -e high`.

The cleaner fix is per-model reasoning facts in `providers.json`; see the
parity table.

## Route B: Anthropic Messages

Use this if you want haest's prompt-cache breakpoints (`cache_control`) and the
Messages API's thinking mapping. haest sends the key as `x-api-key`, which the
Go gateway recognizes (verified: a bogus `x-api-key` returns "Invalid
credential", while no key at all returns "OpenCode Go requires an API key").

```json
{
  "opencode-go-anthropic": {
    "type": "anthropic",
    "baseURL": "https://opencode.ai/inference/go/anthropic",
    "apiKeyEnv": "OPENCODE_API_KEY",
    "headers": {
      "User-Agent": "haest/0.11",
      "x-opencode-session": "haest-local"
    }
  }
}
```

haest appends `v1/messages`, so the final URL is
`https://opencode.ai/inference/go/anthropic/v1/messages`.

Trade-off: haest's Messages parser never reads a cost from the response. It
prices an answer from the `pricing` map instead. The Go gateway does add
`usage.cost` (and `opencode.allowance`) to Messages responses, but haest does
not look at it. With Go that would show list-price spend you do not actually
pay. Chat Completions is the honest route for accounting.

## The one blocker: `x-opencode-session`

Go requires a stable per-conversation session id on every text request:

```text
x-opencode-session: ses_...
```

Verified today against `https://opencode.ai/inference/go`:

```sh
# no header -> 400, before auth is even checked
curl -sS -X POST https://opencode.ai/inference/go/openai/v1/chat/completions \
  -H 'Authorization: Bearer oc_sk_bogus' -H 'Content-Type: application/json' \
  -d '{"model":"kimi-k3","messages":[{"role":"user","content":"hi"}],"max_tokens":1}'
# {"type":"error","error":{"type":"MissingSessionID","message":"Request is missing
#  x-opencode-session and cannot be routed efficiently. ..."}}

# any non-empty value passes the session check and moves on to auth
# (tested: haest, 12345, "not a uuid at all", ses_haest_probe_1 -> 401 Invalid credential)
```

The same check applies to `/anthropic/v1/messages`. The models endpoint does
not need it.

### Stopgap today

A static `headers` entry passes the presence check:

```json
"headers": { "x-opencode-session": "haest-local" }
```

This works, but it is not parity. Go asks for a stable id **per
conversation** so it can keep routing and prompt-cache locality. One constant
puts every conversation in one bucket. Use it only until the patch lands.

### Proper fix: a `sessionHeader` provider key

haest already has the value: `ProviderRequest::routing_key` is the
conversation's session id, set by the runtime at
`crates/haest-runtime/src/build.rs:345`:

```rust
.with_routing_key(hooks.store().session_id())
```

Today only the OpenRouter flavor sends it (as `session_id`). The Go gateway
wants the same value in a header.

Patch points, in haest's own style:

1. `crates/haest-providers/src/send/shell.rs` (`endpoint_options!`): add
   `session_header: Option<String>` and `with_session_header`, plus the Debug
   field. This covers `AnthropicOptions` and `ResponsesOptions`.
2. `crates/haest-providers/src/compat/options.rs`: add the same field and
   setter to `CompatOptions`.
3. `crates/haest-providers/src/registry/custom.rs`:
   - add `sessionHeader` to `ENTRY_KEYS` (line 158) and the table in the
     `CustomProviderConfig` docs;
   - read it in `from_json` (line 318) with `opt_string`;
   - set it in `anthropic_options` (line 391) and `compat_options` (line 405).
4. `crates/haest-providers/src/anthropic/mod.rs::http_request` (line 223):
   after `configured(post, &self.opts.headers)`, add the header from
   `req.routing_key` when `session_header` is set.
5. `crates/haest-providers/src/compat/mod.rs::http_request` (line 204): same,
   after `bearer_post` has applied the static headers, so the runtime value
   wins over a static `headers` entry of the same name.
6. Tests: one per dialect (header present from `routing_key`, absent without
   one, static header overridden), plus a `providers.json` parse test.

Recommended default: if `sessionHeader` is absent and the base URL host is
`opencode.ai` or under it, default the header name to `x-opencode-session`.
Then the Go entry is just `baseURL` + `apiKeyEnv`, and any other gateway can
opt in explicitly.

After the patch the config becomes:

```json
{
  "opencode-go": {
    "type": "openai",
    "baseURL": "https://opencode.ai/inference/go/openai/v1",
    "apiKeyEnv": "OPENCODE_API_KEY",
    "headers": { "User-Agent": "haest/0.11" },
    "sessionHeader": "x-opencode-session"
  }
}
```

Size: about six files and 60 lines including tests. No new dependency, no
protocol change.

## Parity table

| Area | OpenCode | haest today | Workaround / fix |
|---|---|---|---|
| Auth | `/connect` OAuth or Console key | API key only | Create a Console personal key; `apiKeyEnv` |
| Session header | Sent automatically | Not sent; Go returns `400` | Static `headers` stopgap; `sessionHeader` patch |
| Model list | Live `/models` picker | `haest models` is the built-in catalog only | `-m` resolves any id; query the Go endpoint |
| Context window | Per model | 200K fallback for custom providers | `context_window` setting; per-model facts patch |
| Reasoning effort | Per model variants | Per provider entry | Omit, or one entry per model family; per-model facts patch |
| Cost | `usage.cost` plus allowance | Books `usage.cost` (0 on Go) | None; `/budget` will not show Go allowance |
| Allowance and limits | Console page and `/v1/usage` | None | `curl` the usage endpoint; mod or small tool |
| Prompt cache | Automatic, keyed by session | Anthropic breakpoints on `type: anthropic`; Go handles Chat Completions | Use the Anthropic route for Claude models |
| Native web search | Per model | OpenRouter flavor only | Use haest's WebFetch tool |
| Free-tier chat models | Available inside OpenCode | `403` outside OpenCode | Use Go models |

The two per-model gaps (context window and effort) have the same root cause:
`CatalogFacts` only reads `pricing` and `cache` from a `providers.json` entry,
and `model_info` returns `None` when the built-in catalog has no row. A
`contextWindow` map and a `reasoning` map per model would close both without
touching the wire.

## Models

All chat models on the Go endpoint on 2026-12-05. `Go $/mo` is the model's
monthly allowance at list price, from `go.monthly_usage.go`; `free` means no
monthly dollar limit. Context and output are tokens. Refresh with the command
below the table.

| Model | Context | Output | Efforts | Go $/mo | Recommended API |
|---|---:|---:|---|---:|---|
| `beam-contributor` | 1048576 | 131072 | low, medium, high, xhigh, max | free | chat-completions |
| `claude-haiku-5-5` | 1000000 | 128000 | low, medium, high, xhigh, max | 15 | messages |
| `deepseek-v4-pro` | 1000000 | 384000 | high, max | 15 | chat-completions |
| `deepseek-v4.1-flash` | 1000000 | 384000 | low, high, max | 100 | chat-completions |
| `gemini-4-argon` | 1048576 | 65536 | low, medium, high | 15 | interactions |
| `glm-5.3-flash` | 1000000 | 131072 | low, high, max | 60 | chat-completions |
| `glm-5.3` | 1000000 | 131072 | low, high, max | 200 | chat-completions |
| `glm-5.4` | 1000000 | 131072 | low, high, max | 15 | chat-completions |
| `gpt-5.6-luna` | 1050000 | 128000 | none, low, medium, high, xhigh, max | 15 | responses |
| `gpt-6-luna` | 1050000 | 128000 | none, low, medium, high, xhigh, max | 15 | responses |
| `grok-4.7` | 500000 | 500000 | low, medium, high, xhigh | 15 | responses |
| `hy3` | 256000 | 128000 | none, low, high | 60 | chat-completions |
| `hy4-flash` | 1048576 | 65536 | none, high | 100 | chat-completions |
| `hy4-preview` | 1048576 | 65536 | none, high | 30 | chat-completions |
| `hy4` | 1048576 | 65536 | none, high | 60 | chat-completions |
| `iceman-contributor-free` | 262144 | 131072 | - | free | chat-completions |
| `kimi-k3.1-pro` | 1048576 | 1048576 | low, high, max | 60 | chat-completions |
| `kimi-k3` | 1048576 | 1048576 | max | 15 | chat-completions |
| `longcat-2.5` | 1000000 | 262144 | - | 60 | chat-completions |
| `mimo-v2.6-flash` | 1048576 | 131072 | - | 60 | chat-completions |
| `mimo-v2.6-pro` | 1048576 | 131072 | - | 15 | chat-completions |
| `minimax-m3.1-flash` | 1000000 | 524288 | low, medium, high, xhigh, max | 20 | chat-completions |
| `minimax-m3` | 1000000 | 131072 | - | 60 | messages |
| `minimax-m4` | 1000000 | 262144 | low, medium, high, xhigh, max | 15 | chat-completions |
| `muse-spark-1.2-contributor` | 1048576 | 131072 | minimal, low, medium, high, xhigh | 60 | responses |
| `muse-spark-1.3-contributor` | 1048576 | 131072 | minimal, low, medium, high, xhigh | 60 | responses |
| `qwen3.7-plus` | 1000000 | 65536 | - | 60 | messages |
| `qwen3.8-flash` | 1000000 | 131072 | low, medium, xhigh | 30 | messages |
| `qwen3.8-max` | 1000000 | 131072 | low, medium, xhigh | 15 | messages |
| `qwen4-max` | 1000000 | 262144 | low, high, xhigh | 15 | messages |
| `step-5` | 1000000 | 65536 | - | 15 | chat-completions |

`recommended_api` is what OpenCode itself picks. haest only speaks Chat
Completions and Messages; Go translates the rest, so any model works through
either route. The recommendation matters mainly for features haest does not
use (Responses state, Gemini interactions). Each entry also carries
`go.training`, `go.zdr` and `go.limited_regions`, so a client can filter for
private use without scraping the docs page.

Refresh the table:

```sh
curl -sS https://opencode.ai/inference/go/v1/models | jq -r '
  .data[] | select(.type=="chat") |
  [.id, .limit.context, .limit.output,
   ((.capabilities.reasoning.effort // []) | join(", ")),
   (.go.monthly_usage.go // "free"), .recommended_api] | @tsv'
```

### Privacy

The cheap and free rows are not all zero-retention. From the Go page:

- `muse-spark-1.2-contributor`, `muse-spark-1.3-contributor` and
  `beam-contributor` train on your prompts and completions. `iceman-contributor-free`
  is free in exchange for improving the model. Do not point these at private
  code.
- `longcat-2.5` is hosted in China and needs **Global** regions enabled in the
  workspace privacy settings.
- `DeepSeek V4.1 Flash` and `DeepSeek V4 Pro` also need **Global** regions.
  Their 0-day retention rests on a ZDR agreement that renews monthly (current
  one runs through 2026-12-31).
- Retention: Grok 4.7, the GPT Luna models, Claude Haiku 5.5 and Beam
  Contributor are 30 days; Gemini 4 Argon is 55 days; the GLM, Kimi, LongCat,
  MiniMax, Qwen, MiMo, Hy and Step rows are 0-day.

A workspace with no saved privacy settings allows Europe and the United
States, plus Global for requests from China, and blocks paid endpoints that
train on request data. Once an owner or admin saves settings, the allowed
regions can narrow, and a model that needs Global (LongCat, DeepSeek) returns
`403` until Global is enabled. That is a workspace setting, not a haest one.

## Known gotchas

| Symptom | Cause | Fix |
|---|---|---|
| `400 MissingSessionID` | No `x-opencode-session` header | Static header stopgap, or the `sessionHeader` patch |
| `401 Invalid credential` | Wrong key, or a key from a workspace without Go | Create a Console personal key in the Go workspace |
| `403` on one model | Workspace privacy regions, or a free-tier model | Enable Global for restricted models; free-tier models are OpenCode-only |
| `haest models` has no Go models | It lists the bundled catalog only | Expected; `-m opencode-go:<id>` still resolves |
| Spend shows `$0.00` | Go reports `cost: 0` inside the allowance | Expected; check `/v1/usage` for the allowance |
| Compaction at ~160K on a 1M model | No catalog row, so 200K fallback | Set `context_window` |

## Verify it

Without a key, the session check and auth check are enough to prove the wiring:

```sh
# 400 MissingSessionID: the header is mandatory
curl -sS -o /dev/null -w '%{http_code}\n' -X POST \
  https://opencode.ai/inference/go/openai/v1/chat/completions \
  -H 'Authorization: Bearer oc_sk_bogus' -H 'Content-Type: application/json' \
  -d '{"model":"kimi-k3","messages":[{"role":"user","content":"hi"}],"max_tokens":1}'

# 401: the header is accepted, only the key is wrong
curl -sS -o /dev/null -w '%{http_code}\n' -X POST \
  https://opencode.ai/inference/go/openai/v1/chat/completions \
  -H 'Authorization: Bearer oc_sk_bogus' \
  -H 'x-opencode-session: ses_probe' -H 'Content-Type: application/json' \
  -d '{"model":"kimi-k3","messages":[{"role":"user","content":"hi"}],"max_tokens":1}'
```

With a real key:

```sh
export OPENCODE_API_KEY=oc_sk_...
haest -m opencode-go:kimi-k3 -p "say hi"
haest -m opencode-go:kimi-k3 --json -p "say hi" | head -20
```

Check your Go allowance:

```sh
curl -sS https://opencode.ai/inference/go/v1/usage \
  -H "Authorization: Bearer $OPENCODE_API_KEY" | jq
```

The response has `rolling`, `weekly` and `monthly` meters with `status`,
`percent` and `resetsAt`.

## Pointers

OpenCode:

- Go plan, limits, privacy, endpoints: <https://opencode.ai/docs/console/go/>
- Other harnesses, base URLs, session header: <https://opencode.ai/docs/console/harnesses/>
- Claude Code setup with Go (the Messages route): <https://opencode.ai/docs/console/harnesses/claude-code/>
- Console API keys: <https://opencode.ai/docs/console/api/>
- Inference API and cost fields: <https://opencode.ai/docs/console/api/inference/>
- OpenCode providers and custom providers: <https://opencode.ai/docs/providers/>
- Live Go model list: <https://opencode.ai/inference/go/v1/models>
- Go usage: <https://opencode.ai/inference/go/v1/usage>
- Go model and price page: <https://opencode.ai/console/go/#models>

haest:

- `providers.json` keys and types: `crates/haest-providers/src/registry/custom.rs`
- Chat Completions request and usage parsing:
  `crates/haest-providers/src/compat/mod.rs`,
  `crates/haest-providers/src/compat/stream.rs`
- Messages request: `crates/haest-providers/src/anthropic/mod.rs`
- Provider keys and `_COMMAND`: `docs/environment.md`
- `context_window`, `compact_at`: `docs/settings.md`
- The session id that becomes `routing_key`:
  `crates/haest-runtime/src/build.rs:345`

## Bottom line

Go is a normal model gateway that happens to be sold by OpenCode. haest can
use it today with a `providers.json` entry and a static
`x-opencode-session`; the real fix is the `sessionHeader` key described above.
After that, `haest -m opencode-go:kimi-k3` is the whole setup, and the only
remaining differences are per-model facts (window and effort) and the Go
allowance meter.
