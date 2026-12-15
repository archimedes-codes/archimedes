---
status: accepted
date: 2026-12-15
superseded-by:
---

# A `fetch()` global is a SECOND door into the codemode host, so ADR 0089's "only door" sentence narrows — while its "never wider" half stays pinned

## Decision

The `codemode` bridge gains a real JavaScript global, `fetch(url, opts)`, routed to the host
through a new `CodemodeHost` trait method. It amends ADR 0089's threat-model paragraph by
NARROWING one of its two claims and leaving the other untouched.

ADR 0089:97 says, verbatim:

> can reach is a host tool: `tools.<name>(args)` is the only door into the host
> (`__codemodeCall`, `loop/codemode.rs`), and a call that comes through it is contained by the

and ADR 0089:101-103 says, verbatim:

> So a script is granted **the model's own reach, minus what the exclusion lists remove** — never
> wider, and the ADR's whole claim is that "never wider" half; the exclusions make a script strictly
> narrower than the model.

The amendment, in the two halves 0089 itself separates:

1. **The "never wider" half is UNCHANGED and still pinned.** A `fetch` is absent from
   `ALL_TOOLS`, `describeTool("fetch")` finds nothing, and an excluded name reached through the raw
   `__codemodeCall` closure is still refused by name. The pinned form of that half is
   `fetch_is_not_discoverable_through_the_discovery_globals` plus the exclusion pins that already
   existed. Nothing in this change widens a script's reach over the model's.

2. **The "only door" half NARROWS.** `tools.<name>(args)` is no longer the only door into the host;
   `fetch` is a second one. ADR 0089 is **not edited** — ADR 0140:164-166 limits the condensation
   licence to "the files this fold touches, and only for the fold", and 0089 is not in that fold, so
   ADR 0093's append-only rule still governs it and the amendment is this file.

**0089 scopes its claim that way itself**, at the sentence quoted above: "the ADR's whole claim is
that 'never wider' half". So narrowing the "only door" sentence is the ADR's own stated scope, not an
interpretation imposed on it from outside.

## Why the widening is one DOOR and not one CAPABILITY

`fetch_content` is an engine built-in with `ScriptAccess::Allowed` (it is not among
`LOOP_INTERNAL_SCRIPT`'s six exclusions, and `script_access`'s fall-through answers `Allowed`), it
is on two surviving allowlists — `src-tauri/src/agent/session/chat_session.rs:73` and
`src-tauri/src/agent/session/task_assistant.rs:57` — and its `Mode::Raw` path **already calls
`safe_fetch`** (`archimedes-codes-harness-web/src/extract/mod.rs`).

So **a script can already reach the network today**, as
`await tools.fetch_content({ url, mode: "raw" })`. What `fetch` adds is a **call shape** — a JS
global an LLM is trained to expect in a sandbox — **plus write methods and a request body**.
`fetch_content`'s raw path is GET-only: it builds
`FetchOpts { proxy: ctx.web.proxy.clone(), ..Default::default() }`, so no custom method, no
headers, no body. The threat model widens by one door, not by one capability.

## The egress guarantee is `safe_fetch`, and the corridor is bookkeeping

`fetch` is **ungated**, exactly as `fetch_content` and `web_search` are ungated today, because
there is no policy vocabulary in which to express an egress restriction at all:
`POLICIED_TOOLS` is seven filesystem/shell names and `PolicyDirection` has exactly three variants —
`Read`, `Write`, `Shell` — all path-shaped (`archimedes-codes-harness-worker/src/harness/loop/gate.rs`).
Adding `fetch` to that table is not possible without inventing a direction.

So the request leaves through `safe_fetch` and inherits its SSRF guard and nothing else — http/https
only, re-checked per hop; the pre-resolve + blocklist on every resolved address; DNS pinning against
rebinding; five redirects re-checked per hop; the cross-origin credential strip; the 5 MiB body cap;
the 15 s / 10 s timeouts. **No second egress implementation exists**, and `reqwest` is named nowhere
outside `-web`: `archimedes-codes-harness-codemode` depends only on `-core` plus third-party, and
`-worker` names no `reqwest` type. The `reqwest`-typed fields are built by
`FetchOpts::for_codemode_fetch` in `-web`, the crate that owns those types.

The corridor still applies, for **bookkeeping**: a `NestedRow` in `details.calls`, live frames, the
30 s orphan-drain tail, cancellation, and the uniform `{text, isError, details}` triple. It
contributes observability, not safety.

## Consequences

- A script's network reach is unchanged in KIND and widened in SHAPE. The honest sentence is
  "a script can already make an HTTP GET through `fetch_content`; `fetch` adds a global, write
  methods, headers and a body."
- `fetch` is deliberately NOT discoverable through `searchTools` / `describeTool`: both read
  `ALL_TOOLS`, which `install_world` builds from the advertised spec set, and a global is not a
  spec. The model learns `fetch` from `CODEMODE_DESCRIPTION` alone. That is a real
  discoverability cost, recorded in `docs/features/codemode-known-gaps.md` rather than hidden.
- A refusal RESOLVES as `{isError: true, text}` and never throws, so a script branches on it exactly
  as it does for a `tools.*` binding; a throw would reject the script's top-level promise.
- `fetch` returns exactly four keys — `status`, `url`, `contentType`, `body` — mirroring
  `FetchOutcome`'s fields one-for-one. No `truncated` (safe_fetch never truncates; it returns
  `TooLarge`), no `byteLength` (bytes versus JS's UTF-16 code units diverge on any non-ASCII body),
  no `encoded` (the response header map does not exist, so `Content-Encoding` is discarded and the
  compression gap is undetectable rather than merely unhandled).
- The drain arm that lands an un-awaited request is now compiler-enforced: `drain_after_script` is
  an exhaustive `match` whose row-less variants are named, so a future `HostRequest` variant is
  `E0004` instead of a silent drop. The measured consequence of the old shape is recorded in
  `docs/features/codemode-known-gaps.md`.