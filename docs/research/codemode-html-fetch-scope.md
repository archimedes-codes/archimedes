---
status: current
last-verified: 2026-12-21
verified-by: code and documentation research — read-only source review, no tests executed
task: tsk_19604937-4b56-41d0-bbb9-3f13559dd61a
---

# Codemode HTML fetch: scope ruling and current capability

**Pre-implementation snapshot:** the findings below are the original read-only source review at the research base, before the integrated branch added its documentation and test-only pin. They do not claim that tests ran during the research review; see the dated closeout at the end.

## Executive Summary

**Settled question:** what did the original request to “add an HTML-get-to-what-it-is fetch to codemode” mean, and what capability is already present at this checkout?

The original card's three readings no longer describe three unimplemented options. At research base `03b25d2e…` (the `origin/main` ancestor reviewed before implementation), all three capabilities have a current home:

- **Reading A — script access to the existing web tools: already shipped.** A codemode script can call `tools.fetch_content({ url, mode: "readable" })` and receive extracted Markdown in the nested result's `text`. `fetch_content` is an engine built-in, is not excluded from scripts, survives the advertised-set filtering, and is checked again by `enabled_tools` and the nested policy corridor at dispatch (`crates/archimedes-codes-harness-coding/src/tools/exec/registry.rs`, `BUILTIN_TOOLS` / `LOOP_INTERNAL_SCRIPT` / `script_access`; `crates/archimedes-codes-harness-codemode/src/bridge.rs`, `install_world` / `run_nested`).
- **Reading B — a non-tool fetch primitive: already shipped under ADR 0146.** The bridge installs a real `fetch(url, opts)` JavaScript global. It returns `{ status, url, contentType, body }` on success and raw response content in `body`; it does not perform HTML extraction. It is gated by the `fetch_content` entry on `enabled_tools` through `network_gate_tool()`, and its host implementation calls `safe_fetch` (`crates/archimedes-codes-harness-codemode/src/bridge.rs`, `PRELUDE` / `spawn_fetch`; `crates/archimedes-codes-harness-worker/src/harness/loop/codemode.rs`, `network_gate_tool` / `dispatch_fetch`; `docs/decisions/0146-a-fetch-global-is-a-second-door-into-the-codemode-host-and-0089-only-door-sentence-narrows.md`).
- **Reading C — better HTML extraction: a separate quality question, not missing fetch capability.** Readable extraction, raw mode, special-site handlers, article fallback, and render escalation already exist in the web crate and behind `fetch_content` (`crates/archimedes-codes-harness-web/src/extract/mod.rs:29`; `crates/archimedes-codes-harness-web/src/tools.rs:208`). Improving extractor quality would be a new, separately scoped change; it is not needed to make fetching available to scripts.

**Recommended scope ruling:** close the original “add fetch to codemode” ambiguity as **existing capability, not a new implementation request**. If the intended outcome is a single convenience API that combines raw HTTP and readable extraction in one script call, that is a new API-design question and needs its own requirements; it must not be inferred from the old card. Documentation should explicitly show both existing routes. No new ADR is needed to document behavior already decided by ADR 0146; a new ADR would be needed only if a proposal changes the settled threat model or permission semantics.

This report is a read-only source review. It does not claim that the cited tests were executed.

## Findings

### 1. Reading A is present: `tools.fetch_content` already returns usable extracted content

**Verified facts**

- `BUILTIN_TOOLS` registers `web_search`, `fetch_content`, and `get_search_content` as native engine tools. `LOOP_INTERNAL_SCRIPT` excludes only `ask`, `sudo_exec`, `manage_todo_list`, `subagent`, `list_agents`, and `codemode`; `script_access` defaults an otherwise unclassified name to `ScriptAccess::Allowed` (`crates/archimedes-codes-harness-coding/src/tools/exec/registry.rs`, `BUILTIN_TOOLS` / `LOOP_INTERNAL_SCRIPT` / `script_access`).
- The bridge builds its callable list from the host's advertised specs and filters it with `is_script_callable`. Its prelude creates one `tools[name]` wrapper per callable spec (`crates/archimedes-codes-harness-codemode/src/bridge.rs`, `install_world` / `PRELUDE`).
- `exec_fetch_content` defaults to `mode: "readable"`, accepts `"raw"`, applies a bounded `max_chars`, and returns the document as text plus metadata details (`crates/archimedes-codes-harness-web/src/tools.rs:208-333`). In readable mode, `extract` routes GitHub and YouTube specially, fetches through `safe_fetch`, handles PDFs, and falls back to article extraction (`crates/archimedes-codes-harness-web/src/extract/mod.rs:29-94`).
- Nested `tools.*` calls check `is_tool_enabled` before dispatch and then call `gate_nested`; the desktop adapter maps policy `Ask` to the permission gate and `Deny` to a denied result (`crates/archimedes-codes-harness-codemode/src/bridge.rs`, `run_nested` / `dispatch_nested`; `crates/archimedes-codes-harness-worker/src/harness/loop/codemode.rs`, `gate_nested`).

**Scope consequence:** Reading A does not need a feature implementation. The useful evidence for the original done-when is the existing registration, script-callable filtering, nested dispatch corridor, and the web tool's readable-mode implementation. A specific end-to-end test that invokes `tools.fetch_content` from a codemode script is not present in the reviewed test file; that is a test-coverage gap, not evidence that the route is absent.

### 2. Reading B is also present: raw `fetch()` exists and follows the network allow-list

**Verified facts**

- `PRELUDE` defines `globalThis.fetch = async function (url, opts)`. Success returns exactly `status`, `url`, `contentType`, and `body`; refusals resolve with `isError: true` rather than throwing (`crates/archimedes-codes-harness-codemode/src/bridge.rs`, `PRELUDE` / `globalThis.fetch`).
- The host binding carries URL, method, headers, and a string body through `FetchRequest`. It does not return a Fetch-standard `Response`, `Headers`, or `Request` object (`crates/archimedes-codes-harness-codemode/src/bridge.rs`, `FetchRequest` / `HostRequest` / `dispatch_fetch`).
- `spawn_fetch` refuses the global when `network_gate_tool()` names a tool absent from `enabled_tools`. The desktop host returns `Some("fetch_content")` for that proxy (`crates/archimedes-codes-harness-codemode/src/bridge.rs`, `spawn_fetch`; `crates/archimedes-codes-harness-worker/src/harness/loop/codemode.rs`, `network_gate_tool`).
- The desktop implementation builds options with `FetchOpts::for_codemode_fetch`, applies the configured web proxy, and awaits `safe_fetch` with the turn cancellation token. It returns the raw body as lossy UTF-8 (`crates/archimedes-codes-harness-worker/src/harness/loop/codemode.rs`, `dispatch_fetch`).
- `safe_fetch` is the shared egress funnel. It applies HTTP/HTTPS scheme checks, resolved-address blocking and DNS pinning, manual redirect checks, credential stripping on cross-origin redirects, a 5 MiB body cap, and 15-second overall / 10-second connect timeouts (`crates/archimedes-codes-harness-web/src/net.rs`, `safe_fetch` / `safe_fetch_inner`).
- `fetch_is_refused_when_the_network_tool_is_disabled` is a three-leg test: no allow-list permits fetch, an allow-list without `fetch_content` refuses it, and restoring `fetch_content` permits it again (`crates/archimedes-codes-harness-worker/src/harness/loop/tests/codemode.rs:2566-2635`). `fetch_returns_the_status_and_body_of_a_200` covers the four-key success result (`:1794`).

**Scope consequence:** Reading B is not an unimplemented primitive. ADR 0146 already records that `fetch` is a second host door, that it adds methods/headers/body beyond the GET-only raw `fetch_content` path, that it remains ungated by the path-shaped policy vocabulary, and that it is nevertheless gated by `enabled_tools` (`docs/decisions/0146-a-fetch-global-is-a-second-door-into-the-codemode-host-and-0089-only-door-sentence-narrows.md`, sections “Why the widening is one DOOR” and “The egress guarantee is `safe_fetch`”).

### 3. Reading C is distinct: extraction exists, but its quality and coverage are separate questions

**Verified facts**

- Readable mode performs special-site routing, safe HTTP retrieval, PDF detection/extraction, and article extraction. Raw mode returns the fetched body without those transformations (`crates/archimedes-codes-harness-web/src/extract/mod.rs:29-94`).
- `exec_fetch_content` can escalate a readable result to a renderer when `looks_blocked` identifies a blocked status or fewer than 80 extracted words. Raw mode does not take this escalation branch (`crates/archimedes-codes-harness-web/src/tools.rs:258-283`; `crates/archimedes-codes-harness-web/src/extract/mod.rs:117-119`).
- Raw `fetch()` bypasses `exec_fetch_content` and extraction entirely; it calls `safe_fetch` directly. Therefore bare `fetch()` does not provide readable Markdown, special-site extraction, PDF extraction, render escalation, response caching, or `max_chars` truncation (`crates/archimedes-codes-harness-worker/src/harness/loop/codemode.rs`, `dispatch_fetch`; `docs/features/codemode-known-gaps.md` §11).
- The known-gaps document records unresolved `fetch()` issues: it is not discoverable through `searchTools`/`describeTool`, compression support is absent and can be undetectable, un-awaited calls can be lost, and cancellation/refusal result shapes differ from successful results (`docs/features/codemode-known-gaps.md` §11).

**Scope consequence:** if “HTML-get-to-what-it-is” means “readable content,” the existing route is `await tools.fetch_content({ url })` (readable is the default). Readable extraction is performed by the host web tool (`exec_fetch_content` → `extract::extract`); the script receives the extracted Markdown and may filter it in JavaScript. It is not performed inside the script. If it means “raw HTTP plus my own parsing,” the existing route is `await fetch(url)`. If it means “improve readability on difficult sites,” that requires a separately defined extraction-quality target and likely renderer/extractor work; it is not a codemode access gap.

### 4. Permission semantics are settled but must not be overstated

There are three different control questions in the original card; they are not interchangeable.

1. **`enabled_tools` is a capability control.** Nested tool calls check it in `run_nested`; raw `fetch()` checks its `fetch_content` proxy in `spawn_fetch`. Both routes can therefore be disabled (`crates/archimedes-codes-harness-codemode/src/bridge.rs`, `spawn_fetch` / `run_nested` / `dispatch_nested`).
2. **The policy/permission gate is path- and shell-shaped.** `POLICIED_TOOLS` contains `bash`, `read`, `find`, `grep`, `ls`, `write`, and `edit`; `fetch_content` and `web_search` are not in that table (`crates/archimedes-codes-harness-worker/src/harness/loop/gate.rs:20-29`). Thus a nested web-tool call does not produce a file-policy `Ask`/`Deny` verdict merely because it performs network I/O.
3. **ADR 0136's definition-permission behavior is a capability drop with an important limit.** For recognised unpoliced keys including `fetch_content`, a whole-tool deny can remove the name from a produced child tool list; where no rung produced a list, the deny is a no-op because there is no gate verdict behind it (`docs/decisions/0136-a-permission-deny-on-a-key-with-an-advertised-twin-drops-the-tool-as-a-capability-control.md`, “The matrix” and “Honest limits”).

Accordingly, the original question “must a fetch primitive resolve through the registry so the permission prompt keeps applying?” has no universal yes answer. The shipped design distinguishes the nested tool corridor from the raw global: nested calls use the registry and `gate_nested`; raw `fetch()` uses `network_gate_tool()` plus `safe_fetch`, and ADR 0146 explicitly says it is ungated by the policy gate. Adding an egress consent/prompt vocabulary would be a new policy decision, not a detail required to document current behavior.

ADR 0089's statement that `tools.<name>(args)` is the “only door” is narrowed by ADR 0146, which adds `fetch` as a second door while preserving the model-reach/allow-list invariant. Any report that treats ADR 0089 alone as current is reading a superseded premise (`docs/decisions/0089-rquickjs-is-the-codemode-sandbox-engine.md`, threat model; ADR 0146, “Decision”).

**ADR conclusion:** documenting the already-shipped `fetch_content` and `fetch()` routes requires no new ADR. A new ADR is warranted only for a real new trade-off, such as adding egress permission prompts, changing the `enabled_tools` proxy, making `fetch` a discoverable tool, or combining raw and extracted fetch into a new API.

### 5. Sandbox limits do not turn host I/O into a permission boundary

The engine configures a 256 MiB QuickJS memory limit, a 256 KiB stack, and a 300-second script wall clock. Its cancellation design includes a QuickJS interrupt handler for executing bytecode and a `race_turn` future race for host awaits (`crates/archimedes-codes-harness-codemode/src/engine.rs:1-20`, `:21-48`; `crates/archimedes-codes-harness-codemode/src/bridge.rs:29-32`).

The network operation itself runs in the host/tokio side through `safe_fetch`, with its own timeout and cancellation token. The QuickJS memory cap does not account for host response buffers or other process RSS. This matches ADR 0089's warning that the VM limits bound a run, not the blast radius; it is not a reason to add another network implementation (`docs/decisions/0089-rquickjs-is-the-codemode-sandbox-engine.md`, “Threat model” and “One honest limit on the memory cap”).

## Evidence

Primary evidence is local source at research base `03b25d2e…`, the `origin/main` ancestor reviewed before implementation (2026-12-21), not the current or final branch HEAD. The engine is an in-workspace set of crates under `crates/`; the original card's pinned-registry-only premise is stale (`Cargo.toml`, workspace `members` and `default-members`; `src-tauri/Cargo.toml:98-116`).

Key sources, all read directly:

- `crates/archimedes-codes-harness-coding/src/tools/exec/registry.rs` — built-in registration, script exclusions, and `script_access`.
- `crates/archimedes-codes-harness-codemode/src/bridge.rs` — `PRELUDE` / `globalThis.fetch`, `FetchRequest`, `spawn_fetch`, and nested gate/dispatch checks.
- `crates/archimedes-codes-harness-worker/src/harness/loop/codemode.rs` — desktop `network_gate_tool`, nested policy gate, and `dispatch_fetch` / `safe_fetch` dispatch.
- `crates/archimedes-codes-harness-web/src/net.rs` — shared egress controls in `safe_fetch` / `safe_fetch_inner`.
- `crates/archimedes-codes-harness-web/src/extract/mod.rs:29-119` and `crates/archimedes-codes-harness-web/src/tools.rs:208-333` — extraction modes, routing, render escalation, and result shaping.
- `crates/archimedes-codes-harness-worker/src/harness/loop/tests/codemode.rs:1794`, `:2566-2635` — existing raw-fetch success and disabled-network tests.
- `docs/decisions/0089-rquickjs-is-the-codemode-sandbox-engine.md` — original sandbox threat model.
- `docs/decisions/0136-a-permission-deny-on-a-key-with-an-advertised-twin-drops-the-tool-as-a-capability-control.md` — unpoliced-key capability-control semantics and limits.
- `docs/decisions/0146-a-fetch-global-is-a-second-door-into-the-codemode-host-and-0089-only-door-sentence-narrows.md` — accepted decision for the raw `fetch()` global.
- `docs/features/codemode-known-gaps.md` §11 — accepted raw-fetch limitations.

No external sources were needed: the question is answerable from the current repository and its accepted decisions. Credibility is highest for the cited implementation and accepted ADRs. Test names are cited as source pins only; **no tests were run**.

## Unresolved Contradictions

- The original card says there is no `fetch`/`http` global and that Reading B needs a new decision. Current source and ADR 0146 prove that a `fetch` global exists and its allow-list/egress semantics were already decided. The card is stale, not a remaining design ambiguity.
- The original card describes the engine only as a pinned `fulcrum-harness` registry dependency. The current checkout uses in-workspace engine crates under `crates/`; citations in this report use those current paths.
- `docs/features/codemode.md` predates ADR 0146 and does not mention either `fetch_content` script usage or the raw `fetch()` global. Its general callable-set description remains useful, but it is not a complete description of current network capability.
- ADR 0089 says `tools.<name>(args)` is the only host door. ADR 0146 expressly narrows that sentence while retaining the “never wider than the model's enabled reach” half. ADR 0146 is the controlling amendment for current behavior.

## Gaps

1. **Recommended next step — documentation only:** update `docs/features/codemode.md` to show `await tools.fetch_content({ url })` for readable extraction and `await fetch(url)` for raw content, link ADR 0146, and state the `enabled_tools` distinction. This would satisfy the original card's prose/pin intent without implementing a duplicate capability.
2. **Coverage gap:** add or identify a focused end-to-end pin for a script calling `tools.fetch_content`; the reviewed tests strongly pin raw `fetch()` and generic nested dispatch, but no reviewed test specifically invokes `tools.fetch_content` end to end. This is test work, not a missing feature.
3. **Separate product/design question, only if still desired:** define whether a combined raw-plus-readable convenience API is wanted. If so, specify its result shape, extraction behavior, discovery, compression/charset behavior, and permission semantics before planning; do not use the original ambiguous card as approval for that new API.
4. **Existing accepted raw-fetch gaps remain:** discoverability, compression, un-awaited calls, and extraction/render limitations are recorded in `docs/features/codemode-known-gaps.md` §11. They should not be silently represented as solved by this scope ruling.

## Closeout — 2026-12-21

The integrated `feature/codemode-html-fetch` branch separately adds the test-only pin `script_fetch_content_returns_readable_html_and_metadata` in `crates/archimedes-codes-harness-worker/src/harness/loop/tests/codemode_fetch_content.rs` and the `Network fetch from scripts` section in `docs/features/codemode.md`. Those changes close this report's earlier documentation and test-coverage gaps; they do not alter the original read-only findings above, which remain a historical pre-implementation snapshot. No production code was modified by those documentation/test additions, and no tests were run during the research review. This closeout makes no new test-execution claim.
