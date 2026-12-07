import { useEffect, useState } from "react";
import {
  listAgentDefinitionsForSpace,
  listCompletionEntries,
  listSpaceListing,
  getBoard,
  type AgentDefinitionDto,
  type CompletionDirDto,
  type ListingDto,
  type SkillInfo,
  type StageWithTasks,
  type TaskMentionEntry,
  type TaskRow,
} from "../lib/tauri";
import { useSkillCatalog } from "./useSkillCatalog";
import { useTasks } from "../store/tasks";
import { useCatalogPayload, useCatalogRow } from "./useCatalogRow";

/**
 * THE MACHINERY LIVES IN `useCatalogRow.ts` NOW (Task C1 / finding 11c).
 * `useCatalogPayload` and `useCatalogRow` were born private to this file, as the
 * generalisation of `useSkillCatalog`'s hand-rolled `{ key, rows }` state — while
 * `useSkillCatalog` and `useAgentCatalog` each still carried their own copy of the
 * same four cache rules. So the machinery moved out and all three consumers import
 * it: ONE implementation, and no `useCatalogCache` module beside it (the
 * array-shaped `useCatalogRow` API both standalone hooks need already existed
 * here, and a second cache abstraction would have been the finding in reverse).
 * The four rules and the deps/`empty` render-loop reasoning are documented at
 * their new home. WHAT DID NOT MOVE: the two `empty` constants below — their
 * module-level IDENTITY is what this file's test pins, and they belong here.
 */

/**
 * The THREE composer catalogs for a Space (or `null` = user-level /
 * app-scope only) — skills, agents, and the `?` file listing. Mirrors
 * `useSkillCatalog`'s module-level promise cache (the
 * in-flight PROMISE is cached — the two-consumers-same-key in-flight
 * dedupe keeps working; a key change evicts the LEFT key; a key change
 * IMMEDIATELY serves the empty value until the new fetch resolves — a
 * stale Space's rows must never be offered; a failed fetch degrades to
 * the empty value with a `console.error`). Three module-level caches
 * (agents + files + completion), keyed the same way
 * (`spacePath ?? "__global__"`).
 *
 * `null` key: `listAgentDefinitionsForSpace(null)` = user-level only
 * (the `cwd: None` command case); `listSpaceListing(null)` = the empty
 * Listing (no Space, nothing to walk).
 */
const agentsCache = new Map<string, Promise<AgentDefinitionDto[]>>();
const listingCache = new Map<string, Promise<ListingDto>>();
/**
 * The out-of-Space Directory completion rows (ADR 0035), keyed by the
 * token's DIRECTORY PREFIX rather than by the Space — everything else is
 * the same machinery. NOT one of `useMentionCatalogs`' three — it belongs to
 * `useCompletionDir` below. Keying per directory (not per keystroke) is what
 * makes "one listing per directory" true: the engine returns the whole
 * UNFILTERED directory (Task 1) so the renderer filters it synchronously
 * and the token's non-directory tail never invalidates the entry.
 */
const completionCache = new Map<string, Promise<CompletionDirDto>>();

/**
 * The empty `?` listing — a MODULE-LEVEL stable identity, pinned by
 * `the_empty_files_value_is_one_module_constant_across_consumers` in
 * `useMentionCatalogs.test.ts` (mutation-checked: a fresh object literal at the
 * call site reddens it, and reddens NOTHING else — which is why the pin exists).
 * It must not be a fresh literal per render because it is the `empty` argument of
 * `useCatalogPayload`: the caller-side half of the render-loop hazard that hook's
 * deps comment describes. Stated exactly, because the hazard is conditional — the
 * loop needs BOTH a literal caller AND `empty` tracked in those deps, and today
 * neither half holds. Nobody has ever observed the loop; what HAS been observed is
 * a literal caller passing every test in the file, so identity is asserted here
 * rather than predicted.
 */
const EMPTY_LISTING: ListingDto = { entries: [], truncated: false };

/**
 * The empty Directory completion payload — a MODULE-LEVEL stable identity
 * for the same reason `EMPTY_LISTING` exists above (it is the `empty`
 * argument of `useCatalogPayload`), and pinned the same way: the identity
 * assertion in `the_null_dir_prefix_serves_the_stable_empty_dir` reddens when
 * this constant is replaced by a fresh literal at the call site
 * (mutation-checked). The loop itself is conditional — see `EMPTY_LISTING`.
 */
const EMPTY_COMPLETION_DIR: CompletionDirDto = { entries: [], truncated: false };

/**
 * The empty Task catalog — a MODULE-LEVEL stable identity for the same reason
 * `EMPTY_LISTING` exists above: a fresh `[]` per render would give the picker's
 * `tasks` dep a new reference on every render, and that dep is inside the rows
 * memo (`useMentionPicker`'s `pickerRows`), so the memo would re-derive on every
 * render of `ChatStream`. It is a `never[]`-shaped constant rather than
 * `useCatalogRow`'s `EMPTY_ROWS` because that one is private to `useCatalogRow.ts`
 * and this catalog is not a `useCatalogRow` (see the hook below for why).
 */
const EMPTY_TASK_ROWS: TaskMentionEntry[] = [];

/**
 * The four composer catalogs for a Space.
 *
 * `active` is the `#`-token-open flag (Task 4) and its ONLY job is the Task
 * catalog's lazy fetch: see `useTaskMentionCatalog` for why the other three are
 * fetched on mount and this one is not. Callers that render no `#` picker pass
 * `false` — which is every caller but `ChatStream`.
 */
export function useMentionCatalogs(
  spacePath: string | null,
  active = false,
): {
  skills: SkillInfo[];
  agents: AgentDefinitionDto[];
  files: ListingDto;
  tasks: TaskMentionEntry[];
} {
  const skills = useSkillCatalog(spacePath);
  const agents = useCatalogRow(
    agentsCache,
    spacePath,
    listAgentDefinitionsForSpace,
    "listAgentDefinitionsForSpace",
  );
  const files = useCatalogPayload(
    listingCache,
    spacePath,
    listSpaceListing,
    "listSpaceListing",
    EMPTY_LISTING,
  ).payload;
  // The `#` Task Mention catalog (Task 4) rides the SAME mount — see
  // `useTaskMentionCatalog` for why it is a SEPARATE hook and not a fourth row
  // here: this one must never fetch on mount, and `useCatalogRow`'s whole job is
  // fetching.
  const tasks = useTaskMentionCatalog(spacePath, active);
  return { skills, agents, files, tasks };
}

/**
 * The WIRE→VIEW cut for the `#` catalog. `tags` is the ONE field that is not a
 * copy: `TaskRow.tags` is the PARSED form of a nullable column and arrives
 * COMMA-JOINED (`""` for no tags), while the picker filters a TAG LIST and the
 * block writes `tags="a, b"` — so split it HERE, once, rather than at three call
 * sites, and drop the empties (the write grammar in
 * `src-tauri/src/storage/db/tags.rs` refuses a blank tag, so an empty segment can
 * only come from a foreign row). `body` is copied as-is: `null` stays `null`,
 * because a card with no prose has NO body.
 *
 * `?? ""` on the tags is not decoration: the wire type says `tags: string`, but a
 * HAND-WRITTEN board fixture can omit a field the type requires (measured — seven
 * files reddened the whole suite on exactly that), and the store is the one source
 * that does not go through `tsc`. A missing tag list and an empty one are the same
 * answer, so degrading costs nothing.
 */
export function toTaskMentionEntry(card: TaskRow): TaskMentionEntry {
  return {
    id: card.id,
    number: card.number,
    title: card.title,
    tags: (card.tags ?? "").split(",").map((t) => t.trim()).filter((t) => t !== ""),
    stageSlug: card.stageSlug,
    body: card.body,
  };
}

/**
 * THE `#` TASK MENTION CATALOG (Task 4) — the active Space's cards, read out of
 * the BOARD store rather than fetched by the composer. `active` is the caller's
 * "the user has typed `#`" flag, and it is what keeps the seeding write off the
 * boot path.
 *
 * ## WHY THIS IS NOT `useCatalogRow` (the shape the other three catalogs use)
 *
 * `get_board` **WRITES**. A Space with no stages has its five default columns
 * SEEDED by that read (`store/tasks.ts`'s board loader says so explicitly, and
 * `useTaskBoardAutoRefresh`'s header repeats it), so routing the composer's
 * catalog through `useCatalogRow` — which fetches once per Space on MOUNT —
 * would create board columns in every Space a user merely TYPES `#` in, on the
 * boot path, for a catalog nothing rendered. The precedent for the alternative
 * is `store/workflows.ts`'s `snapshotSpaceWorkflow`: **read the cache, else
 * fetch**.
 *
 * So: read `useTasks.getState().boardsBySpace[spacePath]` SYNCHRONOUSLY, and
 * fetch ONLY when the cache is ABSENT **and `active`** (a `#` token is open).
 * That keeps the seeding write off the boot path and off every Space the user
 * never mentions — which is also why `useMentionCatalogs` is called from five
 * surfaces (the composer, the board, the Task dialog, the Workflows node panel,
 * the New Task modal) and only ONE of them can pass `active`.
 *
 * ## THE STATED CONSEQUENCE OF THAT TRADE
 *
 * The first `#` in a Space whose board was never mounted this run costs ONE
 * `get_board`, which seeds that Space's stages. **That is the correct trade** —
 * the user asked for that Space's cards by name — and it must not be "optimised"
 * away by moving the read back to mount time.
 *
 * ⚠ THAT GATE CANNOT SEE A `#` TOKEN THE USER DID NOT TYPE AT THE CARET, and
 * there is a SECOND trigger beside it rather than a replacement for it. A paste
 * never opens a picker (the caret is not inside the token) and a queued prompt
 * has no composer at all, so `sendText` asks for a read of its own — narrowed to
 * the canonical `t<digits>` so a `#42` in prose buys nothing. See
 * `taskMentionsNeedCatalog` and `catalogIsCold` for the two constraints on it:
 * the narrowing, and the synchronous gate that keeps the common send off the
 * await. Fetching on MOUNT instead was measured and is worse — every board
 * surface already calls `load()`, `readBoard` has no in-flight dedupe, and the
 * duplicate reddened 26 pins across 7 files.
 *
 * ## ⚠ THE CATALOG IS A SNAPSHOT, AND THAT IS VISIBLE BEHAVIOUR
 *
 * A tag written in the Task detail dialog does NOT appear in the `#` picker
 * until something else invalidates this: the board store repaints on a card
 * write, this catalog does not re-read (the write path is the store's, and
 * re-reading on every one means a `get_board` per tag edit — a WRITE, per the
 * paragraph above — which is a real cost that deserves its own decision). The
 * user-visible workaround is to switch Space and back. Stated here and in the
 * ADR rather than left to be filed as a cache-invalidation bug later.
 *
 * `null` Space = no active Space: the empty catalog, and NO fetch (there is no
 * `spacePath` to seed and nothing to name).
 */
export function useTaskMentionCatalog(
  spacePath: string | null,
  active: boolean,
): TaskMentionEntry[] {
  // A SYNCHRONOUS store read, and deliberately NOT a zustand subscription: the
  // picker needs the snapshot at the moment a `#` token is open, and subscribing
  // would repaint the composer on every card write in the Space for a catalog
  // nothing is rendering.
  const cached = useTasks.getState().boardsBySpace[spacePath ?? ""];
  // KEYED BY SPACE, deliberately: a plain `useState` would serve Space A's rows
  // while Space B's fetch was in flight — the exact stale-Space window
  // `useCatalogPayload`'s `{ key, payload }` state object exists to close, and
  // this catalog is the one whose rows are the user's own card titles.
  const [fetched, setFetched] = useState<{
    spacePath: string;
    rows: TaskMentionEntry[];
  } | null>(null);
  useEffect(() => {
    // Both gates, and neither alone is enough: no Space means nothing to read,
    // and no `#` token means the seeding write would happen for a catalog nobody
    // has asked for. The cache check is re-read HERE (not from `cached` above)
    // because the effect runs after the board may have painted.
    if (spacePath === null || !active) return;
    if (useTasks.getState().boardsBySpace[spacePath] !== undefined) return;
    let cancelled = false;
    getBoard(spacePath)
      .then((columns) => {
        if (!cancelled) setFetched({ spacePath, rows: flattenBoard(columns) });
      })
      .catch((err) => {
        // Degrades to the EMPTY catalog (logged — the app's convention for a
        // non-critical background fetch failure). An empty catalog means the `#`
        // picker renders no rows and Enter still sends (ADR 0033).
        console.error("getBoard failed:", err);
      });
    return () => {
      cancelled = true;
    };
    // `cached` is deliberately NOT a dep: the effect's job is the CACHE MISS, and
    // re-running on every board repaint would re-issue the read the paragraph
    // above refuses to make automatic. (No eslint-disable line: this repo runs no
    // eslint, so the comment is the whole enforcement and a directive for one
    // would be prose about a tool that does not exist.)
  }, [spacePath, active]);
  if (cached !== undefined) return flattenBoard(cached);
  return fetched !== null && fetched.spacePath === spacePath
    ? fetched.rows
    : EMPTY_TASK_ROWS;
}

/** A board slice → the flat card list, in column order (`sort_order`, then each
 *  column's own `tasks`). Archived cards are INCLUDED: a card in the Archive is
 *  still a card the user may name, and hiding it would make `#t12` expand to
 *  nothing with no explanation.
 *
 * EXPORTED so the send path's on-demand loader (`ChatStream`'s
 * `ensureTaskCatalog`) applies the SAME wire→view cut rather than restating it —
 * a second flattening is how the picker's rows and the send path's expansion would
 * drift into disagreeing about which cards exist. */
export function flattenBoard(columns: StageWithTasks[]): TaskMentionEntry[] {
  return columns.flatMap((column) =>
    column.tasks.map((card) => toTaskMentionEntry(card.task)),
  );
}

/**
 * The out-of-Space completion rows for ONE directory (ADR 0035). `null`
 * = no out-of-Space token open; it maps to the `__global__` cache key and
 * the command's `None` arm, which touches no filesystem at all.
 *
 * `null` is still a FETCH: the wrapper is called with `null` on that cache miss
 * (exactly as `listSpaceListing(null)` is), so "no token costs nothing" is a
 * RUST-side guarantee, pinned there, and NOT something a hook test can show by
 * absence — an assertion here that the fetcher was not called could never go
 * green, and mutation-checked, a client-side short-circuit for `null` reddens
 * `the_null_dir_prefix_serves_the_stable_empty_dir` rather than passing quietly.
 *
 * ONE accepted consequence of the machinery being shared: the LEFT key is evicted
 * (the same rule the Space catalogs use, so a directory edited on disk mid-session
 * is re-listed), which also means re-entering a directory you walked away from
 * reads it again instead of serving the row set you left behind. That is the
 * freshness half of the trade — stale rows must never be insertable into a token
 * that no longer names their directory.
 *
 * THE OTHER HALF OF THE GAP (why the return shape is a pair and not the DTO).
 * Freshness is served by serving `empty` for a key that has not landed — which
 * leaves the picker with ZERO ROWS for one IPC round trip, and the row count is
 * what gates the Enter intercept in `ComposerRow` (ADR 0033's "a picker is never
 * a gate" is implemented as "no rows, so nothing to intercept"). So a blank
 * picker is not merely a STALENESS question, it is an INPUT question: while the
 * rows for the directory the user just clicked into are in flight, Enter would
 * send the half-typed `?/home/u/.config/htop/` instead of waiting for the row it
 * was about to be offered. `pending` is that signal: true ONLY while a fetch for
 * the CURRENT non-null `dirPrefix` has not settled, false for `null`, false for
 * a cache hit that has settled, false after a resolve AND false after a REJECT
 * (a dead directory is blank forever, so a flag derived from "rows arrived"
 * would swallow Enter there for good). It is derived from the fetch SETTLING —
 * never from a timer. Pinned clause by clause in `useMentionCatalogs.test.ts`
 * and end-to-end in `ChatStream.test.tsx`.
 *
 * The returned WRAPPER object is a fresh literal each render (React does not
 * care; nothing memoises on it), so the half that carries the identity promise
 * is `.dir`: it stays the module-level `EMPTY_COMPLETION_DIR` while empty, and
 * `ChatStream` uses `.dir` (never the wrapper) as its `useMemo` dep. That is why
 * the identity assertions in `useMentionCatalogs.test.ts` read through `.dir`.
 *
 * ADR 0035's own note is worth correcting when it is next read: it reasoned
 * about this window ONLY as a staleness question — "blank is better than stale
 * and insertable" — and the half that was MISSING is the input half, that
 * blankness is also what removes the Enter intercept. Both halves are true; the
 * fix keeps the blankness (it is still the right answer for stale rows) and
 * holds Enter still for the one round trip it takes to know which one this is.
 */
export function useCompletionDir(dirPrefix: string | null): {
  dir: CompletionDirDto;
  pending: boolean;
} {
  const { payload, pending: rawPending } = useCatalogPayload<CompletionDirDto>(
    completionCache,
    dirPrefix,
    listCompletionEntries,
    "listCompletionEntries",
    EMPTY_COMPLETION_DIR,
  );
  return {
    dir: payload,
    // `dirPrefix === null` is NOT a pending fetch even though the hook still
    // calls the fetcher with `null` on that cache miss (see above): with no
    // out-of-Space token open there is no descent in flight to wait for, and a
    // flag that counted that fetch would swallow Enter in an ordinary composer.
    pending: dirPrefix !== null && rawPending,
  };
}

/**
 * TEST-ONLY: clear the agents + files + completion module-level caches (the
 * `clearSkillCatalogCache` pattern from `useSkillCatalog` — the skills
 * cache itself is cleared by `clearSkillCatalogCache()`, which the
 * consuming test files' `beforeEach` already calls). Without the clear,
 * a key cached by an earlier test in the file serves WARM rows and the
 * gap-state / called-once assertions fail.
 */
export function clearMentionCatalogsCache(): void {
  agentsCache.clear();
  listingCache.clear();
  completionCache.clear();
}
