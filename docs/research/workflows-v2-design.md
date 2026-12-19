---
status: current
last-verified: 2026-12-18
verified-by: research (web + codebase @ d5f18807) & interactive design session
---

# Workflows v2 Design — Edge Rules, Canvas UX, and Ralph Loops

> **Topic slug:** `workflows-v2`
> **Worktree / branch:** `/home/daniel/Coding/Archimedes/archimedes-workflows` (`feature/workflow-improvements`)

---

## Settled Terminology

Uses the canonical `CONTEXT.md` vocabulary (**Space**, **Stage**, **Stage transition**, **Task**, **Session**, **Auto-chain**, **Workflows canvas**, **Workflow settings panel**, **Task badge**, **Ready mark**) and introduces three new workflow concepts:

- **Transition rule**: The execution policy attached to a single **Stage transition** (edge): `auto` (continue when finished vs. manual), `outcome` (optional `mark_done` match), and `session_mode` (`new` | `keep` | `compact`).
- **Action node**: A non-column node on the **Workflows canvas** stored in `workflow_actions` (never rendered as a column on the **Task board**). Initial kinds: **`Then` (Sequence)** and **`Pull next` (Queue / Ralph loop)**.
- **Loop run** (`workflow_loop_runs`): A per-**Space** run record bounding an unattended multi-**Task** Ralph loop (`max_tasks`, cumulative `ceiling_usd`, `consecutive_failures` circuit breaker) so safety bounds do not reset when a loop advances from Task A to Task B.

---

## Chosen Approach & Why

Three coordinated upgrades turn the **Workflows canvas** from a thin Stage-property editor into a first-class visual workflow builder:

1. **Move transition rules from Stages onto Edges (`workflow_edges`).**
   - **Stages** own what happens *while* a Task is there (`label`, `on_enter_skill`, `prompt_prefix`, `sort_order`, `position_x/y`).
   - **Edges** own *when* and *how* a Task leaves (`auto`, `outcome`, `session_mode`).
   - This lets a single Stage accept different handoffs from different origins (e.g., `Backlog → Implement` as `Manual · New`, `Specify → Implement` as `Auto · Keep & compact`, `Review → Implement (failed)` as `Auto · Keep`).
2. **Overhaul the Workflows canvas UX using native `@xyflow/react@13.0.3` primitives.**
   - Eliminate the clumsy add-in-sidebar + hunt-for-handle + edit-edges-in-node-dropdown loop by adding trailing `+` quick-add handles, drop-wire-to-add (`onConnectEnd`), clickable edges with inline rule pills + Edge Inspector, zoom-invariant `<EdgeToolbar>` (`+` splice / `×` delete), proper v13 `fitViewOptions` (`padding: '15%'`), and grouped `<Controls>`.
3. **Introduce n8n-style Action nodes (`Then` + `Pull next`) for "this then that" Ralph loops.**
   - Keeps **Stage nodes** (board columns) visually and structurally distinct from **Action nodes** (automation steps).
   - Solves "move Task A to `Archive`, *then* pull the next Task B from `Backlog`" cleanly without misrepresenting it as parallel branching of a single Task, and adds cross-task loop safety bounds.

---

## Rejected Options & Trade-offs

| Decision | Rejected Option(s) | Why Rejected |
|---|---|---|
| Transition rule ownership | Keep `auto` on Stage, put only `session_mode` on Edge; or Stage default + Edge override | Splits one mental question ("what happens on this arrow?") across two surfaces and creates inheritance surprises. |
| Manual / stored Session reuse | Honor `keep` / `compact` only on live Sessions or only on Auto transitions | Inconsistent: clicking a Manual `Keep & compact` edge on a card would silently start a fresh Session instead of honoring the rule drawn on the canvas. |
| Ralph loop representation | Two ports on a Stage (Right = move, Bottom = "Then"); or hidden "Then" rule on the `Done → Archive` edge; or chaining `Pull next` directly after `Archive` | Dedicated `Then` (Sequence) + `Pull next` Action nodes match the user's explicit "one step with 2 ordered outputs" mental model, avoid overloading `Archive`'s outgoing edges, and establish an extensible Action-node primitive for future automations. |

---

## Section 1: Data Model & Transition Rules

### 1.1 `workflow_edges` Table
A dedicated table lets edges carry rich rules and connect Stages ↔ Action nodes uniformly:

- `id TEXT PRIMARY KEY` (`edg_<uuid>`)
- `space_path TEXT NOT NULL`
- `source_kind TEXT NOT NULL` (`'stage' | 'action'`)
- `source_id TEXT NOT NULL` (stage `slug` or action `id`)
- `source_port TEXT NOT NULL DEFAULT 'out'` (`'out'` for Stages; `'1'`, `'2'`, … for `Then` nodes)
- `target_kind TEXT NOT NULL` (`'stage' | 'action'`)
- `target_id TEXT NOT NULL`
- `sort_order INTEGER NOT NULL DEFAULT 0` (priority order; `[0]` remains the primary next step)
- `auto INTEGER NOT NULL DEFAULT 0` (`true` = auto-advance on finish; `false` = manual)
- `outcome TEXT` (nullable; matched against `mark_done(outcome)`)
- `session_mode TEXT NOT NULL DEFAULT 'new'` (`'new' | 'keep' | 'compact'`)

### 1.2 Session Handoff Semantics (`session_mode`)
- **`new`**: Move Task → spawn fresh Session → link in `task_sessions` at destination Stage → send destination Skill + extra prompt.
- **`keep`**: Move Task → reuse Task's latest Session (resuming it if stored) → **update `task_sessions.stage_slug` to destination** → send destination Skill + extra prompt.
- **`compact`**: Move Task → reuse Task's latest Session (resuming it if stored) → **update `task_sessions.stage_slug` to destination** → queue `compact_session` with handoff instructions → send destination Skill + extra prompt.
  - Relies on `AgentLoop`'s verified ordering (`crates/archimedes-codes-harness-worker/src/harness/loop.rs:1401-1433`): queued `ControlCmd::Compact` drains and runs to completion before `prompt_queue` is polled.
- **Fallbacks:**
  - Task has no linked Session yet → `keep` and `compact` fall back to `new`.
  - External ACP Session (no Worker handle for `compact_session`) → `compact` falls back to `keep` with a visible system note.

### 1.3 Session Stage Tracking & Execution Timing
- **Mutable `task_sessions.stage_slug` on reuse:**
  - Updating `task_sessions.stage_slug` (plus recording a transition sequence / `stage_entered_at`) ensures:
    - Sidebar **Task badge** reflects the Session's current Stage.
    - `Db::get_board`'s stage-scoped ready bell works in the new Stage.
    - `advise.rs` resolves outgoing edges from the new Stage and dedupes against the current transition rather than relying solely on a newer `task_sessions.rowid`.
- **Mid-turn vs. settle dispatch:**
  - `mark_done(outcome)` persists `sessions.ready = 1` and `sessions.advance_outcome = outcome` immediately.
  - Because `SessionManager::send_prompt_with_images` refuses while `pending_turn` is active (`src-tauri/src/agent/session/mod.rs:2172-2181`), transitions with `session_mode = 'keep' | 'compact'` **defer dispatch until turn settle** (`workflowChain.ts`), when the Session is idle. `session_mode = 'new'` continues to work immediately or on settle.
  - **Manual launches** (Task card button / detail modal) read the matching edge's `session_mode` and honor `new` / `keep` / `compact` identically.

### 1.4 Backward-Compatible Migration
- Existing `stages.next_slugs` + `stages.next_outcomes` + `stages.auto` + destination `stages.on_enter` migrate into `workflow_edges` rows (`auto` from source Stage; `session_mode = 'compact'` if destination `on_enter == 'compact'`, else `'new'`).
- Unconfigured Stages (`next_slugs IS NULL`) continue falling back to `sort_order + 1` until explicitly configured.
- Stage-level `auto` and `on_enter` controls are retired from the UI.

---

## Section 2: Workflows Canvas UX Overhaul

Built on installed `@xyflow/react@13.0.3` primitives while preserving one-way store authority:

1. **Trailing `+` Quick-Add on Output Handles** (`useNodeConnections` + `useConnection`):
   - Unconnected output handles show a subtle `──(+)` stub; connected handles reveal `+` on hover. Automatically hidden during manual wire drags.
   - Clicking `+` opens a compact **Quick Add popover**:
     - **New Stage** (name + optional Skill picker → creates Stage, positions downstream, wires edge).
     - **Connect existing Stage** (wire without dragging across the canvas).
     - **Add Action** (`Then (Sequence)` or `Pull next task`).
2. **Drop-Wire-to-Add (`onConnectEnd` + `screenToFlowPosition`):**
   - Dragging a wire from any output handle and dropping on blank canvas opens the same Quick Add popover at the drop point and auto-wires the new node.
3. **Clickable Custom Edges & Edge Inspector:**
   - `<BaseEdge interactionWidth={24}>` + `<EdgeLabelRenderer>` clickable rule pill (`⚡ Auto · Compact`, `⚡ Auto · Keep`, `failed · Keep`, etc.).
   - Visual wire encoding: solid animated = `Auto`; dashed muted = `Manual`; distinct accent dashed arc = `Pull next` loop-back.
   - Selecting an edge (`edgesFocusable`, `elevateEdgesOnSelect`) switches the **Workflow settings panel** into **Edge Inspector** mode (Trigger: `Auto`/`Manual`, Session handoff: `New` / `Keep` / `Keep & compact`, optional Outcome, Priority, Delete).
   - Stage settings panel stays focused on Stage fields (`Label`, `Skill`, `Extra prompt`, `Order`, `Delete`, plus clickable outgoing-edge summary links).
4. **Zoom-Invariant `<EdgeToolbar>` (`+` splice & `×` delete):**
   - Hovering or selecting an edge reveals crisp midpoint controls to splice a new Stage/Action between `A` and `B` (`A → C → B`) or delete the wire in one click.
5. **Framing, Controls & Node Polish:**
   - Fix v13 `fitViewOptions` (`padding: '15%'`, `maxZoom: 1.1`, `minZoom: 0.4` — in v13 numeric padding is pixels, not fractions).
   - Bottom-left `<Controls>` grouping Zoom in / Zoom out / Fit view / **Tidy up**, plus optional toggleable `<MiniMap zoomable pannable>`.
   - Cleaner Stage card hierarchy (role icon, title, card count, Skill & Extra prompt chips; `Auto` badge moves off the Stage onto the edge) + hover/select `<NodeToolbar>` for quick actions.

---

## Section 3: Action Nodes & Ralph Loop (`Then` + `Pull next`)

### 3.1 `workflow_actions` Table
Separate from `stages` so Action nodes never appear as columns on the **Task board**:
- `id TEXT PRIMARY KEY` (`act_<uuid>`)
- `space_path TEXT NOT NULL`
- `kind TEXT NOT NULL` (`'sequence' | 'pull_next'`)
- `label TEXT` (optional user label)
- `config_json TEXT NOT NULL DEFAULT '{}'`
- `position_x REAL`, `position_y REAL`

### 3.2 Action Kinds
1. **`Then` (Sequence, `kind: 'sequence'`):**
   - 1 input handle, `N` numbered output handles (`1`, `2`, …, default 2, extensible via `+ Add step` in inspector).
   - Executes outputs strictly in numeric order when reached by a completing transition (e.g., `Done ──[Auto]──▶ Then`, Port `1` → `Archive`, Port `2` → `Pull next`).
   - Connect-time validation: at most one output may target a **Stage** (moving *this* Task); remaining outputs target Action nodes so parallel moves of one Task cannot be wired.
2. **`Pull next` (Queue / Ralph loop, `kind: 'pull_next'`):**
   - Config: `sourceStageSlug` (e.g., `backlog`), `targetStageSlug` (optional — defaults to `sourceStageSlug`'s primary outgoing Stage, e.g., `research`), optional `tagFilter`, plus loop bounds (`maxTasks`, `ceilingUsd`, `maxConsecutiveFailures`).
   - Renders a distinct dashed loop-back wire to its source/target Stage on the canvas.
   - **Selection policy:** Top Task in `sourceStageSlug` by `tasks.sort_order ASC` (matching optional `tagFilter`), skipping any Task with a live Session or an open `workflow_runs` row. Always launches the pulled Task in a **fresh Session**.
   - **Empty queue:** Exits cleanly with a quiet summary note (`"Loop finished: Backlog is empty"`).

### 3.3 Cross-Task Safety (`workflow_loop_runs`)
Because `workflow_runs` is per-Task (`UNIQUE(task_id)`), a Ralph loop crossing from Task A to Task B needs Space-level loop tracking:
- `workflow_loop_runs`: `id`, `space_path`, `action_id`, `started_at`, `finished_at`, `tasks_completed`, `consecutive_failures`, `total_steps`, `total_cost_usd`, `stop_reason`.
- **Bounds & Controls:**
  - `max_tasks` cap (default `10`).
  - Cumulative `ceiling_usd` across all Tasks in the loop.
  - Consecutive failure circuit breaker (default `2` — trips on cancelled / `max_tokens` / error turns and pauses for a human).
  - Natural pause on `ask` / permission gates.
  - Visible **Active loop indicator + Stop loop** button in the UI so the user can halt the loop cleanly before the next Task is pulled.

### 3.4 `WorkflowDocument` v2 & Saved Workflows
- Bump `WorkflowDocument` to `version: 2` (`actions: WorkflowActionSpec[]`, enriched `edges` with `fromPort`, `auto`, `outcome`, `sessionMode`).
- `parseWorkflowDocument` continues accepting `version: 1` documents and upgrades them in-memory so existing `*.workflow.json` files and `localStorage` Saved Workflows remain backward-compatible.

---

## Open Questions / Next Step (for `specify` Planning)

1. **ADR capture:** Write ADRs for (a) moving transition rules onto `workflow_edges` and making `task_sessions.stage_slug` mutable on Session reuse, and (b) introducing `workflow_actions` + `workflow_loop_runs` for Ralph loops.
2. **SQLite schema & `advise.rs` dedupe mechanics:** Decide the exact transition counter / `stage_entered_at` column on `task_sessions` (or `workflow_step_log`) so `advise.rs` dedupes `keep`/`compact` transitions cleanly without double-advancing on settle.
3. **Implementation phasing:** Recommended 3-PR or 3-phase breakdown inside `specify`:
   - **Phase 1:** `workflow_edges` schema + migration + `session_mode` (`new`/`keep`/`compact`) + `task_sessions.stage_slug` update + settle-path dispatch.
   - **Phase 2:** Canvas UX overhaul (`@xyflow/react` v13 custom edges, Edge Inspector, `<EdgeToolbar>`, trailing `+` handle, `onConnectEnd` drop-to-add, `<Controls>` & `fitViewOptions`).
   - **Phase 3:** `workflow_actions` (`Then` + `Pull next`) + `workflow_loop_runs` safety bounds + Stop-loop UI + `WorkflowDocument` v2.
