import { create } from "zustand";
import type { ImageRef } from "../lib/chatAttachments";
import { describeIpcError } from "../lib/ipcError";
import type { Message } from "../lib/sessionTypes";
import {
  cancelSession,
  chatEnsureScratchpadSession,
  chatListSessions,
  chatPromoteScratchpadSession,
  chatResumeSession,
  chatStartSession,
  closeSession,
  deleteSession as deleteSessionCommand,
  loadHistory,
  scratchpadClearSession,
  sendPrompt,
  setSessionArchived,
  setSessionConfigOption,
  type ChatSessionRecord,
  type SessionConfigOption,
  type SessionInfo,
} from "../lib/tauri";
import { rowToMessages } from "../lib/transcript/reducer";
import { useInteractive, type ChecklistItem } from "./interactive";
import { mergeTranscript } from "./transcriptMerge";
import { registerLiveTranscriptIdProvider } from "./transcriptPins";
import { useSessions } from "./sessions";
import { retireAcceptedExecutionDirectories } from "./executionDirectoryCleanup";

/**
 * The Chat Client Mode's store (ADR 0135) — the third narrowed session tenant.
 *
 * Shaped like `store/taskAssistant.ts` with the `spacePath` keying REMOVED: a
 * Chat session owns its own cwd (`<app_data_dir>/chat-workspace/`) and belongs to
 * no Space, so all three of its commands take no path and every slice here is
 * app-wide rather than per-Space. That is also why the state is a single
 * `activeSessionId` / `sessions` / `loading` / `error` instead of four
 * `…BySpace` maps — there is exactly one Chat surface on screen at a time.
 *
 * THE TRANSCRIPT LIVES IN `useSessions`, NOT HERE. `messages`, `inTurn`,
 * `stopReasons`, `history` and `compacting` stay in the session store keyed by
 * session id, because `App`'s view-independent `listenSessionUpdate` fills
 * `messages[sessionId]` for ANY id. Only the resumed-history hydration and the
 * tenant's own session list are Chat's. Those two lists are deliberately NOT
 * `useSessions.sessions` / `historySessions` / `archivedSessions`: Task 7's
 * isolation is exactly that a Chat session appears in none of them, which is what
 * keeps Chat rows out of the Spaces sidebar (and is also why
 * `useChatSessionDerivations` cannot be reused here — its
 * `sessionKindDerivations` input walks those three lists and would report a Chat
 * session as neither live nor known).
 */
export const mergeChatTranscript = mergeTranscript;

export interface ChatState {
  activeSessionId: string | null;
  /** Every Chat id whose Worker this store has already started or resumed.
   *
   *  THE SELECTED CHAT AND AN ATTACHED CHAT ARE DIFFERENT FACTS, and conflating
   *  them is the A → B → A defect. Leaving a chat does not close its Worker —
   *  this surface has no close verb and the rail has no close button — so after
   *  selecting B the active id is B and re-selecting A passes the
   *  `activeSessionId === sessionId` check in `resumeSession` and would call
   *  `chat_resume_session` a second time. The engine's `attach` has no
   *  already-attached check: it spawns, `send_start`s and `insert`s over the map
   *  entry, so a SECOND Worker lands on A's id and the displaced handle is
   *  dropped without `send_close`, whose exit is then read as a crash and fires
   *  `session-stalled` on the session the person is looking at. The coding
   *  surface gets this guard for free from "is the id already open?", which tests
   *  membership in `useSessions`' three lists — and a Chat id is in NONE of them
   *  by design (ADR 0135 D5), so the membership answer cannot stand in here and
   *  the tenant has to hold its own registry.
   *
   *  An APPEND-ONLY array (never mutated in place, so `getInitialState()` — and
   *  with it `resetStores()` — still describes an empty registry). It is never
   *  emptied by navigation: "New chat" clears `activeSessionId` and must NOT
   *  forget these ids, or walking back into a chat becomes the one path that
   *  double-attaches a Worker onto a session nobody closed. */
  attachedSessionIds: readonly string[];
  /** The Chat tenant's own workspace directory — `<app_data_dir>/chat-workspace/`.
   *
   *  ONE VALUE FOR THE WHOLE TENANT, and that is a consequence of the design
   *  rather than a shortcut: every Chat Session shares one canonical `cwd` (ADR
   *  0135 D1 — there is no per-chat folder), so the directory a transcript's
   *  relative paths resolve against is a tenant fact, not a per-session one. It
   *  is therefore captured once from the first `SessionInfo.cwd` this store ever
   *  receives and reused for every chat, including one whose transcript has since
   *  been released.
   *
   *  WHY IT IS STORED AT ALL: `App.tsx` mounts one `SpaceCwdProvider` around the
   *  whole content ternary, and its value is the SELECTED CODING session's folder.
   *  The reused transcript components (`OpenAnchor`, `ToolCallCard`) read that
   *  context to resolve a relative path, so without an override a relative link in
   *  a Chat transcript opens a same-named file in whatever coding project was last
   *  touched — the wrong file, in a folder this Session was never given. Chat
   *  overrides the provider with this value. `null` until the first session
   *  resolves, and `null` is the SAFE value: `crate::open` refuses a relative path
   *  with no cwd (`relative-without-cwd`) rather than guessing.
   *
   *  What it does NOT do is confine. `crate::open`'s join is `PathBuf::join`,
   *  explicitly "NOT canonicalised and NOT checked against the _Boundary_ — the
   *  _Boundary_ confines the **Agent**, never the user's own click"
   *  (`src-tauri/src/open.rs`). External open was never boundary-governed, so
   *  this is a CORRECTNESS fix: it makes the click open the file the transcript
   *  meant instead of a same-named file in someone's coding project. Do not
   *  describe it as a sandbox anywhere — there is nothing here that a `..` in a
   *  relative path would have to obey. */
  workspaceDir: string | null;
  sessions: ChatSessionRecord[];
  resumedHistory: Record<string, Message[]>;
  activeConfigOptions: SessionConfigOption[] | null;
  /** Whether Chat Mode is currently showing its Scratchpad view instead of a listed chat. */
  scratchpadOpen: boolean;
  /** Active Chat Scratchpad session (persistent across restarts, hidden from Chats list). */
  scratchpadSession: SessionInfo | null;
  scratchpadConfigOptions: SessionConfigOption[] | null;
  scratchpadLoadingHistory: boolean;
  scratchpadPromoting: boolean;
  scratchpadClearing: boolean;
  loading: boolean;
  error: string | null;

  loadSessions: () => Promise<void>;
  startSession: () => Promise<string | null>;
  resumeSession: (sessionId: string) => Promise<void>;
  setScratchpadOpen: (open: boolean) => void;
  ensureScratchpadSession: () => Promise<SessionInfo | null>;
  sendScratchpadPrompt: (text: string, images?: ImageRef[]) => Promise<void>;
  setScratchpadConfigOption: (optionId: string, value: string) => Promise<void>;
  cancelScratchpadTurn: () => Promise<void>;
  clearScratchpad: () => Promise<void>;
  promoteScratchpad: () => Promise<string | null>;
  /** Step the surface back to its no-session state — this is what "New chat" does.
   *
   *  BUMPING `resumeToken` IS THE POINT of this verb, and it is why the field
   *  cannot be cleared with a bare `useChat.setState({ activeSessionId: null })`
   *  from a component. A resume clicked a moment ago is still in flight, and its
   *  failure arm restores `previousSessionId` for as long as it still believes it
   *  owns the selection; clearing only the state field leaves that belief intact,
   *  so the failed resume re-selects the very chat the person just dismissed and
   *  their next message goes to the old conversation. Taking a newer token is what
   *  retires those in-flight rollbacks — so this is a load-bearing verb, not a
   *  one-line wrapper around a `string | null`. It deliberately does NOT touch
   *  `attachedSessionIds`: leaving a chat does not close its Worker, and a later
   *  click back into it must still be refused. */
  clearActiveSession: () => void;
  sendPrompt: (text: string, images?: ImageRef[]) => Promise<void>;
  /** Update a config option (e.g. model / thinking level) for the active Chat session, starting one lazily if none is active. */
  setConfigOption: (optionId: string, value: string) => Promise<void>;
  /** Interrupt the ACTIVE chat's in-flight turn (`cancel_session`).
   *
   *  The Chat surface has no Escape handler — that key belongs to `ChatStream`,
   *  which Chat mode deliberately does not mount — so without this verb a long
   *  answer could only be interrupted by quitting the app. The id comes from the
   *  store rather than the caller, so a component cannot cancel a session the
   *  tenant does not own. */
  cancelTurn: () => Promise<void>;
  /** Stop a Chat session: cancel an active turn, or close an idle live Worker. */
  stopSession: (sessionId: string) => Promise<void>;
  /** Archive a Chat session (reversible) and close its live Worker if running. */
  archiveSession: (sessionId: string) => Promise<void>;
  /** Restore an archived Chat session to the main Chats list. */
  unarchiveSession: (sessionId: string) => Promise<void>;
  /** Permanently delete a Chat session and its transcript. */
  deleteSession: (sessionId: string) => Promise<void>;
  clearError: () => void;
}

export const useChat = create<ChatState>((set, get) => {
  const setLoading = (value: boolean) => set({ loading: value });
  const setError = (error: string | null) => set({ error });

  /** THE ONE IN-FLIGHT START, shared by every concurrent caller.
   *
   *  `sendPrompt` mints the session when `activeSessionId` is still `null`, and
   *  the FIRST prompt of a fresh chat is exactly when two submits can overlap:
   *  both read the field before the first `chat_start_session` resolves, and each
   *  starts its own chat — the transcript then splits across two sessions and the
   *  rail shows two rows for one conversation. Sharing the promise makes the
   *  second caller await the FIRST chat instead.
   *
   *  A closure `let` rather than a state field, for the same five reasons
   *  `store/sessions.ts` gives for its own (`inFlightToggles`,
   *  `newSessionInFlight`, …): it is a transient promise, not observable state —
   *  putting a `Promise` in the store would re-render every subscriber for a
   *  value nothing renders. It therefore survives `resetStores()`, which cannot
   *  reach a `let`; that is safe here because the `finally` below clears it on
   *  EVERY arm (success and failure alike), so no promise — and in particular no
   *  rejected one — is ever left standing for the next caller to inherit. */
  let startInFlight: Promise<string | null> | null = null;

  /** THE MONOTONICALLY RISING RESUME TOKEN, and the reason `loading` is counted.
   *
   *  A rail click can take TWO round trips before the transcript is on screen
   *  (`chat_resume_session` spawns a Worker, then `load_history` reads the page;
   *  the already-attached path takes one). `activeSessionId` must therefore be
   *  written by the MOST RECENT CLICK and not by whichever request happens to
   *  resolve last — otherwise clicking A and then B lands on A whenever A's Worker
   *  spawns slower, and the next prompt goes to a chat nobody picked.
   *
   *  Each call takes a token at its START and claims the selection only while its
   *  own token is still the newest. A stale request still caches its page — the
   *  write is keyed by its own id, so it is correct data for its own key and
   *  concurrent reads commute — it simply no longer wins the selection.
   *
   *  THE TOKEN IS ALSO THE ROLLBACK'S AUTHORITY, and that is what makes every
   *  writer of `activeSessionId` responsible for bumping it. A failed resume may
   *  restore its `previousSessionId` only while nothing newer has selected
   *  something; "something newer" is a rail click (`resumeSession` bumps on entry),
   *  a fresh chat (`startSession` bumps when it selects), and a `New chat`
   *  (`clearActiveSession` bumps). A component that cleared the field with a bare
   *  `setState` instead would leave an in-flight rollback believing it still owns
   *  the selection, and it would then re-select the chat the person just
   *  dismissed — the rollback's TARGET can be right and its AUTHORITY wrong, which
   *  is why the bump lives behind a verb and not inside a component.
   *
   *  A closure `let` for the same reasons as `startInFlight`: a counter is
   *  transient bookkeeping, not anything a component renders. */
  let resumeToken = 0;

  /** HOW MANY resumes are in flight. `loading` is ONE boolean for the whole
   *  tenant, so a plain set/clear would let the FIRST settle unlock the composer
   *  while a second resume is still spawning — and a prompt through that gap
   *  targets a chat whose Worker is not up yet. Counted, so the lock lifts only
   *  when the LAST one settles. */
  let resumesInFlight = 0;

  /** THE CHATS WHOSE LAST RESUME ATTEMPT FAILED — the rollback's TARGET filter.
   *
   *  `previousSessionId` is read from `activeSessionId`, and a click WRITES that
   *  field before its own resume resolves. So clicking cold A and then cold B
   *  hands B a rollback target of A: an id a PREVIOUS click claimed but whose own
   *  resume may also fail. Restoring it would put the composer on a chat with no
   *  Worker, and because A is then the SELECTED id, the `activeSessionId ===
   *  sessionId` early return makes A impossible to re-click — a dead chat the
   *  person cannot even reopen. An id in this set is therefore never a valid
   *  rollback target, and the fallback is `null`: the surface's own no-session
   *  state, whose composer mints a fresh chat on the first prompt, and which
   *  leaves every rail row clickable again.
   *
   *  A closure `Set` for the same reason as `resumeToken` and `resumesInFlight`:
   *  `resetStores()` walks the store's data fields and cannot reach a `let`, so a
   *  bookkeeping value that must not survive as STATE would be a lie there. It is
   *  released on the evidence that matters: an id LEAVES the set on any successful
   *  resume, because a resume that spawned its Worker proves the chat is alive
   *  again. It is deliberately NOT cleared when a retry starts — while a retry is
   *  in flight the chat is still unproven, and a rollback that guesses `null` is
   *  always safe (the surface falls back to its no-session state) where a rollback
   *  that guesses a dead chat is the defect this set exists to remove. */
  const failedResumeIds = new Set<string>();
  const configOptionsBySession = new Map<string, SessionConfigOption[]>();
  let scratchpadEnsureInFlight: Promise<SessionInfo | null> | null = null;

  /** Take the tenant-wide loading lock for one resume and return its release.
   *
   *  A pair of functions rather than `setLoading(true/false)` at the two ends of
   *  a `try`, because `loading` is a SINGLE boolean shared by every chat: with a
   *  plain set/clear, the first resume to settle would unlock the composer while a
   *  second is still spawning a Worker, and a prompt through that gap targets a
   *  chat that cannot answer it yet. */
  const acquireResume = () => {
    resumesInFlight += 1;
    setLoading(true);
    let released = false;
    return () => {
      // Double-release would drive the counter negative and unlock a lock some
      // other resume still holds, so the release is idempotent by construction.
      if (released) return;
      released = true;
      resumesInFlight -= 1;
      if (resumesInFlight === 0) setLoading(false);
    };
  };

  /** Record that a chat now has a live Worker behind it. Idempotent, and it
   *  returns the SAME array when the id is already listed (no re-render for a
   *  no-op write). */
  const markAttached = (sessionId: string) =>
    set((state) =>
      state.attachedSessionIds.includes(sessionId)
        ? {}
        : { attachedSessionIds: [...state.attachedSessionIds, sessionId] },
    );

  /** Record the tenant's workspace directory from a `SessionInfo`.
   *
   *  Called on BOTH tenant entry points, because either can be the first one this
   *  mount runs: `startSession` for a new chat, `resumeSession` for one reached
   *  from the rail. Guarded so a no-op write costs no re-render — every Chat
   *  Session shares this one directory, so after the first call the value is
   *  always already right. */
  const rememberWorkspace = (cwd: string | undefined | null) => {
    if (!cwd) return;
    set((state) => (state.workspaceDir === cwd ? {} : { workspaceDir: cwd }));
  };

  /** Hydrate the Chat session's per-id config, context usage, and cumulative
   *  cost into the shared id-keyed maps so `SidePane` (`SessionConfigBlock`,
   *  `SessionCostLine`) renders the same live controls as Spaces mode without
   *  adding Chat ids to `useSessions`'s three session lists (ADR 0135). */
  const hydrateSessionInfo = (info: SessionInfo) => {
    if (info.configOptions) {
      configOptionsBySession.set(info.sessionId, info.configOptions);
      if (get().activeSessionId === info.sessionId) {
        set({ activeConfigOptions: info.configOptions });
      }
      useSessions.getState().applyConfigOptions(info.sessionId, info.configOptions);
    }
    if (info.contextUsage) {
      useSessions.setState((st) => ({
        contextUsage: {
          ...st.contextUsage,
          [info.sessionId]: info.contextUsage,
        },
      }));
    }
    if (info.costUsd != null) {
      useInteractive.getState().seedCostFromRow(info.sessionId, info.costUsd);
    }
  };

  return {
    activeSessionId: null,
    attachedSessionIds: [],
    workspaceDir: null,
    sessions: [],
    resumedHistory: {},
    activeConfigOptions: null,
    scratchpadOpen: false,
    scratchpadSession: null,
    scratchpadConfigOptions: null,
    scratchpadLoadingHistory: false,
    scratchpadPromoting: false,
    scratchpadClearing: false,
    loading: false,
    error: null,

    loadSessions: async () => {
      try {
        const sessions = await chatListSessions();
        set({ sessions, error: null });
      } catch (err) {
        setError(describeIpcError(err));
      }
    },

    startSession: async () => {
      // ONE start at a time, whoever asks. `sendPrompt` below is the caller that
      // makes this load-bearing (two prompts fired before the first resolves),
      // but the guard is on the ACTION so a second `ChatSidebar`-style caller
      // cannot walk past it either.
      if (startInFlight) return startInFlight;

      const start = (async () => {
        setError(null);
        setLoading(true);
        try {
          const info = await chatStartSession();
          // The Worker is now live on this id, so the id is ATTACHED — not merely
          // selected. Without this, "New chat" and then clicking the fresh row
          // would resume it a second time onto its own running Worker.
          //
          // THE TOKEN GOES UP WITH THE SELECTION. A fresh chat is a selection like
          // any other, so it supersedes any resume still in flight — and a resume
          // that then fails must not write its `previousSessionId` back over the
          // chat the person is now typing into. Bumped HERE, at the write, and not
          // when `startSession` was entered: a start that FAILS selected nothing,
          // and an in-flight resume's rollback must stay valid in that case.
          resumeToken += 1;
          set({ activeSessionId: info.sessionId });
          markAttached(info.sessionId);
          // Same reason as in `resumeSession`: the tenant's own `SessionInfo.cwd`
          // is the only trustworthy spelling of the folder this transcript's
          // relative paths belong to.
          rememberWorkspace(info.cwd);
          hydrateSessionInfo(info);
          // The refresh is best-effort: the session EXISTS once the command
          // resolved, so a failed re-read must not throw the fresh id away.
          const sessions = await chatListSessions().catch(
            () => get().sessions,
          );
          set({ sessions });
          return info.sessionId;
        } catch (err) {
          setError(describeIpcError(err));
          return null;
        } finally {
          setLoading(false);
        }
      })();

      startInFlight = start;
      try {
        return await start;
      } finally {
        // Cleared on EVERY arm — a REJECTED start must not be the promise every
        // later caller awaits, or the surface could never start a chat again.
        if (startInFlight === start) startInFlight = null;
      }
    },

    resumeSession: async (sessionId) => {
      if (get().scratchpadOpen) {
        set({ scratchpadOpen: false });
      }
      if (get().activeSessionId === sessionId) return;
      // THE TOKEN, taken before anything is awaited. Every write of
      // `activeSessionId` below happens at a call's START, so the newest click
      // always wins the selection outright; the token is what the FAILURE arm
      // needs, because rolling the selection back must not clobber a click that
      // arrived while this request was in flight.
      const token = ++resumeToken;
      const previousSessionId = get().activeSessionId;
      if (get().attachedSessionIds.includes(sessionId)) {
        // THE ONE CASE THE REGISTRY MUST NOT BLOCK: a chat whose Worker has DIED.
        // Before this registry existed, clicking a crashed chat was the accidental
        // respawn — it issued a fresh `chat_resume_session` and got a new Worker.
        // A registry that only ever grows would turn every Chat Worker crash into
        // a permanently unrunnable chat, and the Chat surface cannot compensate:
        // it mounts no `SessionStalledBanner` (that lives in `ChatStream`, which
        // Chat mode deliberately does not mount), so there is no Resume button to
        // offer instead. So "attached" means "attached AND STILL ALIVE", and
        // liveness is read from `useSessions.stalled` — the map `App`'s
        // `session-stalled` listener fills BY ID (ADR 0025), so it answers for a
        // tenant id even though that id is in none of the three SESSION lists.
        if (useSessions.getState().stalled[sessionId] === undefined) {
          // The Worker is already running for this id, so this is a SWITCH. But
          // the transcript may NOT be, and that is the case this branch used to
          // get wrong: ADR 0073's `releaseUnseenTranscripts` runs on a Space
          // switch and on `openSession`, and its keep-set is `sessions` ∪ in-flight
          // ∪ subagents — a set a Chat id is in by design (D5). So walking to
          // Spaces, opening a coding Session, and coming back DELETES
          // `useSessions.messages[sessionId]`, and this branch used to assume it
          // was still there and just swap the id, painting an empty transcript
          // over a chat that had one.
          //
          // Which half is gone depends on how the chat was reached, and the two
          // halves are not symmetric:
          //
          //  • a chat STARTED in this mount has NO `resumedHistory` page at all —
          //    every message it has ever produced is a live frame in
          //    `useSessions.messages`. A release therefore blanks it completely.
          //    This is the severe case, and it is what the re-read below fixes.
          //  • a chat RESUMED from the rail keeps its whole page in
          //    `resumedHistory` (the resume reads `load_history` with NO limit, so
          //    `messages_page`'s unbounded arm returns every row), so a release
          //    costs only the live frames streamed SINCE that resume.
          //
          // So the test is "is the durable page missing?" and NOT "is the live arm
          // missing?". A missing live arm alone is the ordinary state of a chat
          // nobody has prompted yet, and re-reading on that would put a
          // `load_history` round trip on every click of an idle rail row. The
          // partial loss in the second case is real and is recorded on the
          // tenant-eviction card rather than papered over here: the cure is an
          // eviction that knows about tenant ids, not a re-read on every switch.
          const liveGone =
            useSessions.getState().messages[sessionId] === undefined;
          const pageGone = get().resumedHistory[sessionId] === undefined;
          // "Has this chat ever completed a turn?" `stopReasons[sessionId]` is
          // written by `turnCompleted` on EVERY settle and is NOT one of the arms
          // `releaseUnseenTranscripts` deletes (it removes `messages` and `history`
          // only), so it survives the eviction and is the only durable evidence
          // left that there was anything to lose. Without it the condition would
          // fire on every click of a brand-new or idle chat -- a `load_history`
          // round trip per rail click, for a transcript that was always empty.
          const hadContent =
            useSessions.getState().stopReasons[sessionId] !== undefined;
          if (liveGone && pageGone && hadContent) {
            // Re-read the transcript WITHOUT touching the Worker — no
            // `chat_resume_session`, so no second `attach` on a live id. On
            // failure fall through: the switch below is then a no-op write,
            // because the selection was already claimed above. An empty transcript
            // is worse than before, but a stuck `error` line on a chat you are
            // merely browsing is worse than that, and the switch must not fail.
            //
            // CLAIM THE SELECTION BEFORE THE ROUND TRIP. Two hazards live in the
            // gap between the click and the write, and they point in OPPOSITE
            // directions, which is why writing the id after the `await` cannot fix
            // both:
            //
            //  • a prompt fired during the read targets the chat the person just
            //    LEFT, because the write has not landed yet;
            //  • a SECOND rail click during the read is CLOBBERED when the older
            //    request returns and writes its own id back over the newer one.
            //
            // Selecting first closes both: the id is correct for the whole window,
            // and nothing after the `await` touches `activeSessionId`. The only
            // post-await write is `resumedHistory[sessionId]`, KEYED BY THE ID IT
            // FETCHED, so a late response is still correct data for its own key and
            // concurrent reads commute — which is also why no "do I still own the
            // selection?" guard is wanted here: the page is worth caching even when
            // the person has already moved on.
            //
            // The transcript is briefly EMPTY, and that is the honest render: both
            // arms are known-missing at this point — that is exactly what
            // `liveGone && pageGone` asserts — so the alternative was showing the
            // PREVIOUS chat's messages while this one's loaded. `loading` locks the
            // composer for the duration.
            set({
              activeSessionId: sessionId,
              activeConfigOptions: configOptionsBySession.get(sessionId) ?? null,
            });
            const releaseReRead = acquireResume();
            try {
              const page = await loadHistory(sessionId);
              const hydrated = page.rows.flatMap((row) => rowToMessages(row));
              set((state) => ({
                resumedHistory: {
                  ...state.resumedHistory,
                  [sessionId]: hydrated,
                },
              }));
              return;
            } catch {
              /* fall through to the switch */
            } finally {
              // Runs on the success arm too — a `return` inside `try` still runs
              // `finally` — so the lock cannot be left held and freeze the
              // composer on a chat that is now perfectly usable. Putting this in
              // `catch` instead would be the original bug wearing a different hat.
              releaseReRead();
            }
          }
          // The Worker is already running for this id, so this is a SWITCH and
          // nothing else: no `chat_resume_session` (that is the double-attach).
          // When the transcript IS still here we deliberately do not re-read it —
          // the merged view is already correct, and a re-read would replace a
          // longer live transcript with the older page.
          set({
            activeSessionId: sessionId,
            activeConfigOptions: configOptionsBySession.get(sessionId) ?? null,
          });
          return;
        }
        // STALLED: fall through and re-attach. `markAttached` is idempotent, so
        // the registry does not grow a second entry for the same id.
      }
      setError(null);
      // CLAIM THE SELECTION UP FRONT — the same fix as the re-read branch above,
      // applied to the path EVERY OLDER CHAT TAKES. This is the common case, not
      // the rare one: `chat_resume_session` spawns a Worker and THEN `load_history`
      // reads the page, so the window is hundreds of milliseconds wide. Writing the
      // id after both would let whichever request RESOLVES LAST win the selection,
      // which is whichever Worker spawns faster — clicking A and then B could land
      // on A, and the next prompt would go to a chat nobody picked.
      set({
        activeSessionId: sessionId,
        activeConfigOptions: configOptionsBySession.get(sessionId) ?? null,
      });
      const releaseResume = acquireResume();
      try {
        const info = await chatResumeSession(sessionId);
        // The tenant's own folder, for the transcript's relative paths. Read from
        // the command's own `SessionInfo.cwd` rather than reconstructed on the
        // frontend — the tenant is the only thing that knows where it put this
        // workspace, and `chat_workspace.rs` owns both of its spellings.
        rememberWorkspace(info.cwd);
        hydrateSessionInfo(info);
        const page = await loadHistory(sessionId);
        if (
          Array.isArray(page.todos) &&
          page.todos.length > 0 &&
          !(sessionId in useInteractive.getState().todos)
        ) {
          useInteractive
            .getState()
            .applyTodoUpdate(sessionId, { todos: page.todos as ChecklistItem[] });
        }
        const hydrated = page.rows.flatMap((row) => rowToMessages(row));
        // Keyed by this call's own id, so a response that arrives after the person
        // has clicked elsewhere is still correct data for its own key.
        set((state) => ({
          resumedHistory: {
            ...state.resumedHistory,
            [sessionId]: hydrated,
          },
        }));
        markAttached(sessionId);
        // This chat just spawned a Worker, so it is ALIVE and a later rollback may
        // legitimately land on it again. The release is what keeps the set from
        // growing across a session (and across a test file): an id is only ever
        // read as a rollback target, and a stale entry would deny a live chat.
        failedResumeIds.delete(sessionId);
        // The re-spawn cleared the condition, so the flag goes with it — the
        // mirror of what `sessions.ts`'s own `resumeSession` does inside its
        // multi-field `set`. This is load-bearing and not tidiness: the STALLED
        // branch above reads this very flag, so a resume that left it set would
        // re-attach on EVERY later click and re-open the double-attach defect the
        // registry exists to close. Guarded so a healthy resume writes no state.
        if (useSessions.getState().stalled[sessionId] !== undefined) {
          useSessions.getState().clearStalled(sessionId);
        }
      } catch (err) {
        setError(describeIpcError(err));
        // THIS CHAT IS DEAD — its Worker never spawned, so it is not something a
        // later rollback may select. See `failedResumeIds`.
        failedResumeIds.add(sessionId);
        // ROLL THE CLAIM BACK — this is the price of claiming the selection
        // before the round trip. The pane is already showing `sessionId`, so a
        // resume that failed must not leave the person typing into a chat whose
        // Worker never spawned.
        //
        // CONDITIONAL ON STILL OWNING THE TOKEN, and that condition is the whole
        // reason the token exists: if a NEWER click arrived while this request was
        // in flight, restoring `previousSessionId` would silently undo the chat
        // the person chose most recently — which is the defect this commit exists
        // to remove, reintroduced through the failure arm.
        //
        // AND THE TARGET MUST ITSELF BE USABLE. `previousSessionId` was read from
        // `activeSessionId`, which a click writes BEFORE its own resume resolves,
        // so after two cold clicks B's target is A — an id whose own resume may
        // also be about to fail. Restoring it would select a chat with no Worker
        // and then make it un-clickable (the `activeSessionId === sessionId` early
        // return), so a chat known to have failed this round is never a target and
        // the fallback is `null`: the surface's no-session state, whose composer
        // mints a fresh chat, and which leaves every rail row clickable again.
        if (token === resumeToken) {
          set({
            activeSessionId:
              previousSessionId && !failedResumeIds.has(previousSessionId)
                ? previousSessionId
                : null,
          });
        }
      } finally {
        // The counted release, NOT `setLoading(false)`: an unconditional clear
        // would both unlock a composer another resume still holds and leave the
        // counter above zero for every later call, since the counter — like
        // `startInFlight` — is closure state `resetStores()` cannot reach. It
        // stays balanced because this arm runs on success and failure alike.
        releaseResume();
      }
    },

    sendPrompt: async (text, images) => {
      const trimmed = text.trim();
      const hasImages = Boolean(images && images.length > 0);
      if (!trimmed && !hasImages) return;
      setError(null);

      // The first prompt is what mints the session: a person who has never
      // chatted has no `activeSessionId`, and the surface renders an ENABLED
      // composer for exactly that reason.
      let sessionId = get().activeSessionId;
      if (!sessionId) {
        sessionId = await get().startSession();
        if (!sessionId) return;
      }

      const sessions = useSessions.getState();
      const imageRefs = hasImages ? images : undefined;
      if (imageRefs) {
        sessions.addUserMessage(sessionId, trimmed, imageRefs);
      } else {
        sessions.addUserMessage(sessionId, trimmed);
      }
      sessions.beginTurn(sessionId);

      // Unawaited: Rust `send_prompt` resolves only when the turn settles, and
      // does not echo a `user_message_chunk` back to the frontend. Awaiting it
      // here is the bug — the composer would stay locked for the whole turn and
      // the user's own line would arrive late.
      const call = imageRefs
        ? sendPrompt(sessionId, trimmed, imageRefs)
        : sendPrompt(sessionId, trimmed);
      void call
        .then((stopReason) => {
          useSessions.getState().turnCompleted(sessionId, stopReason);
          // REFRESH THE RAIL, and why this is a re-read rather than an event
          // subscription. The rail's rows come from `chat_list_sessions`, and the
          // title a row shows is the nullable `sessions` column that read LEFT
          // JOINs in. `startSession` refreshed the list BEFORE any prompt existed,
          // so the row it painted had no title; and the engine's `session-titled`
          // event updates only `useSessions`' three lists, which deliberately
          // exclude Chat ids (ADR 0135 D5) — so nothing would ever repaint it and
          // the rail read "Untitled" until the surface remounted. Subscribing to
          // `session-titled` here is the other answer and it is the LARGER change:
          // `ChatWorkspace` has no title event today, so it would mean a new
          // listener, a new subscription lifecycle and a new store field, when one
          // extra read of a list this surface already reads twice does the job.
          // The title is generated off the FIRST prompt, so by the time a turn
          // settles it exists in the database — the settle is exactly the moment a
          // re-read starts paying for itself.
          //
          // SUCCESS ARM ONLY: `loadSessions` CLEARS `error` on success, so running
          // it after a failed send would wipe the sentence the person needs to
          // read. Best-effort in every other way — the turn already settled, so a
          // failed re-read must not reach the caller.
          void get().loadSessions();
        })
        .catch((err: unknown) => {
          // Settle the turn anyway: a stuck `inTurn` locks the composer forever.
          useSessions.getState().turnCompleted(sessionId, "end_turn");
          setError(describeIpcError(err));
        });
    },

    setConfigOption: async (optionId, value) => {
      let sessionId = get().activeSessionId;
      if (!sessionId) {
        sessionId = await get().startSession();
        if (!sessionId) return;
      }
      const options = await setSessionConfigOption(sessionId, optionId, value);
      configOptionsBySession.set(sessionId, options);
      if (get().activeSessionId === sessionId) {
        set({ activeConfigOptions: options });
      }
      useSessions.getState().applyConfigOptions(sessionId, options);
    },

    cancelTurn: async () => {
      // The id is read HERE, at click time, exactly the way
      // `store/sessions.ts`'s `stopSession` reads `inTurn` at click time: a value
      // threaded through from a render could be a tick stale, and the command
      // takes an id it cannot second-guess.
      const sessionId = get().activeSessionId;
      if (!sessionId) return;
      try {
        // `cancelSession` (NOT `closeSession`): the agent resolves the open prompt
        // with `stopReason: "cancelled"` and the Worker is KEPT, so the chat stays
        // promptable. The pending `sendPrompt` promise then resolves on its own and
        // its `.then` settles `inTurn` through `turnCompleted`, so this action
        // writes no turn bookkeeping itself — clearing `inTurn` here would only
        // unlock the composer a beat before the turn actually stopped.
        await cancelSession(sessionId);
      } catch (err) {
        setError(describeIpcError(err));
      }
    },

    stopSession: async (sessionId) => {
      if (useSessions.getState().inTurn[sessionId]) {
        await cancelSession(sessionId);
        return;
      }
      await closeSession(sessionId);
      set((state) => {
        const nextAttached = state.attachedSessionIds.filter(
          (id) => id !== sessionId,
        );
        if (state.activeSessionId === sessionId) {
          resumeToken += 1;
          return {
            attachedSessionIds: nextAttached,
            activeSessionId: null,
            activeConfigOptions: null,
          };
        }
        return { attachedSessionIds: nextAttached };
      });
      if (useSessions.getState().stalled[sessionId] !== undefined) {
        useSessions.getState().clearStalled(sessionId);
      }
    },

    archiveSession: async (sessionId) => {
      const before = get();
      const entry = before.sessions.find((s) => s.sessionId === sessionId);
      if (!entry || entry.archived) return;
      const wasAttached = before.attachedSessionIds.includes(sessionId);
      await setSessionArchived(sessionId, true);
      set((state) => {
        const sessions = state.sessions.map((s) =>
          s.sessionId === sessionId ? { ...s, archived: true } : s,
        );
        const attachedSessionIds = state.attachedSessionIds.filter(
          (id) => id !== sessionId,
        );
        if (state.activeSessionId === sessionId) {
          resumeToken += 1;
          return {
            sessions,
            attachedSessionIds,
            activeSessionId: null,
            activeConfigOptions: null,
          };
        }
        return { sessions, attachedSessionIds };
      });
      if (wasAttached) {
        await closeSession(sessionId).catch((err) => {
          console.error(
            `failed to close the archived chat session ${sessionId}:`,
            err,
          );
        });
      }
    },

    unarchiveSession: async (sessionId) => {
      const entry = get().sessions.find((s) => s.sessionId === sessionId);
      if (!entry || !entry.archived) return;
      await setSessionArchived(sessionId, false);
      set((state) => ({
        sessions: state.sessions.map((s) =>
          s.sessionId === sessionId ? { ...s, archived: false } : s,
        ),
      }));
    },

    deleteSession: async (sessionId) => {
      const wasAttached = get().attachedSessionIds.includes(sessionId);
      if (wasAttached) {
        await closeSession(sessionId).catch((err) => {
          console.error(
            `failed to close chat session ${sessionId} before delete:`,
            err,
          );
        });
      }
      await deleteSessionCommand(sessionId);
      retireAcceptedExecutionDirectories([sessionId]);
      useInteractive.getState().applyTodoClear(sessionId);
      configOptionsBySession.delete(sessionId);
      failedResumeIds.delete(sessionId);
      set((state) => {
        const { [sessionId]: _removed, ...restHistory } = state.resumedHistory;
        const sessions = state.sessions.filter(
          (s) => s.sessionId !== sessionId,
        );
        const attachedSessionIds = state.attachedSessionIds.filter(
          (id) => id !== sessionId,
        );
        if (state.activeSessionId === sessionId) {
          resumeToken += 1;
          return {
            sessions,
            attachedSessionIds,
            resumedHistory: restHistory,
            activeSessionId: null,
            activeConfigOptions: null,
          };
        }
        return {
          sessions,
          attachedSessionIds,
          resumedHistory: restHistory,
        };
      });
    },

    setScratchpadOpen: (open) => {
      set({ scratchpadOpen: open });
    },

    ensureScratchpadSession: async () => {
      const existing = get().scratchpadSession;
      // THE CACHE IS A CACHE, NOT A LIVENESS PROOF (Greptile #271). Nothing
      // clears `scratchpadSession` on a Worker crash — the close and crash
      // events never touched it — so treating it as "the Worker is alive" made
      // a crash unrecoverable: reopening the Scratchpad only calls ensure when
      // the field is EMPTY, and a direct send (Resend) kept targeting the dead
      // Worker. Liveness is read the way the Chat rail's resume reads it:
      // `useSessions.stalled`, the map `App`'s `session-stalled` listener fills
      // BY ID. A stalled id falls through to the backend call below, which
      // re-attaches the SAME stored session (`chat_ensure_scratchpad_session`
      // finds the `scratchpad_sessions` marker that outlives the crash).
      //
      // THE CONSERVATIVE HALF OF THE JUDGEMENT, stated plainly: only the CRASH
      // case re-attaches the same saved session here. A CLOSED scratchpad is a
      // deliberate act, and reviving a closed session on every reopen would be
      // the less conservative reading of the same field — a close is not a
      // crash, and this verb deliberately does not second-guess one.
      if (
        existing &&
        useSessions.getState().stalled[existing.sessionId] === undefined
      ) {
        return existing;
      }
      if (scratchpadEnsureInFlight) return scratchpadEnsureInFlight;

      const task = (async (): Promise<SessionInfo | null> => {
        setError(null);
        set({ scratchpadLoadingHistory: true });
        try {
          const info = await chatEnsureScratchpadSession();
          rememberWorkspace(info.cwd);
          if (info.configOptions) {
            configOptionsBySession.set(info.sessionId, info.configOptions);
            useSessions.getState().applyConfigOptions(info.sessionId, info.configOptions);
          }
          if (info.contextUsage) {
            useSessions.setState((st) => ({
              contextUsage: {
                ...st.contextUsage,
                [info.sessionId]: info.contextUsage,
              },
            }));
          }
          if (info.costUsd != null) {
            useInteractive.getState().seedCostFromRow(info.sessionId, info.costUsd);
          }
          set({
            scratchpadSession: info,
            scratchpadConfigOptions: info.configOptions ?? null,
          });
          // THE RE-ATTACH PROVES LIFE. A cached id that arrived here after the
          // Worker had crashed (the `stalled` arm above) is alive again the
          // moment the backend re-attached it, so the flag is cleared exactly
          // like the Chat rail's resume clears it — otherwise every later
          // ensure would re-attach a session that is now healthy.
          if (useSessions.getState().stalled[info.sessionId] !== undefined) {
            useSessions.getState().clearStalled(info.sessionId);
          }
          const page = await loadHistory(info.sessionId);
          if (
            Array.isArray(page.todos) &&
            page.todos.length > 0 &&
            !(info.sessionId in useInteractive.getState().todos)
          ) {
            useInteractive
              .getState()
              .applyTodoUpdate(info.sessionId, { todos: page.todos as ChecklistItem[] });
          }
          const hydrated = page.rows.flatMap((row) => rowToMessages(row));
          set((state) => ({
            resumedHistory: {
              ...state.resumedHistory,
              [info.sessionId]: hydrated,
            },
          }));
          return info;
        } catch (err) {
          setError(describeIpcError(err));
          return null;
        } finally {
          set({ scratchpadLoadingHistory: false });
        }
      })();

      scratchpadEnsureInFlight = task;
      try {
        return await task;
      } finally {
        if (scratchpadEnsureInFlight === task) scratchpadEnsureInFlight = null;
      }
    },

    sendScratchpadPrompt: async (text, images) => {
      const trimmed = text.trim();
      const hasImages = Boolean(images && images.length > 0);
      if (!trimmed && !hasImages) return;
      setError(null);

      let info = get().scratchpadSession;
      // A CACHED ID IS NOT A LIVE WORKER, here too — the residual half of
      // Greptile #271. `ensureScratchpadSession` reads liveness from
      // `useSessions.stalled`, but this caller consulted the cache only when it
      // was EMPTY, so a crash that landed `session-stalled` on the cached id
      // short-circuited past the re-attach and pushed the prompt into the dead
      // Worker. The SAME predicate as ensure, reading the SAME field: a stalled
      // id falls through to `chat_ensure_scratchpad_session`, which re-attaches
      // the SAME stored session and clears the flag on success.
      if (info && useSessions.getState().stalled[info.sessionId] !== undefined) {
        info = null;
      }
      if (!info) {
        info = await get().ensureScratchpadSession();
        if (!info) return;
      }
      const sessionId = info.sessionId;
      const sessions = useSessions.getState();
      const imageRefs = hasImages ? images : undefined;
      if (imageRefs) {
        sessions.addUserMessage(sessionId, trimmed, imageRefs);
      } else {
        sessions.addUserMessage(sessionId, trimmed);
      }
      sessions.beginTurn(sessionId);

      const call = imageRefs
        ? sendPrompt(sessionId, trimmed, imageRefs)
        : sendPrompt(sessionId, trimmed);
      void call
        .then((stopReason) => {
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err: unknown) => {
          useSessions.getState().turnCompleted(sessionId, "end_turn");
          setError(describeIpcError(err));
        });
    },

    setScratchpadConfigOption: async (optionId, value) => {
      let info = get().scratchpadSession;
      // The same cache-is-not-liveness judgement as `sendScratchpadPrompt`: a
      // stalled id is not a Worker a config write can reach, so it falls through
      // to the re-attach instead of trusting the cache.
      if (info && useSessions.getState().stalled[info.sessionId] !== undefined) {
        info = null;
      }
      if (!info) {
        info = await get().ensureScratchpadSession();
        if (!info) return;
      }
      const options = await setSessionConfigOption(info.sessionId, optionId, value);
      configOptionsBySession.set(info.sessionId, options);
      set({ scratchpadConfigOptions: options });
      useSessions.getState().applyConfigOptions(info.sessionId, options);
    },

    cancelScratchpadTurn: async () => {
      const sessionId = get().scratchpadSession?.sessionId;
      if (!sessionId) return;
      try {
        await cancelSession(sessionId);
      } catch (err) {
        setError(describeIpcError(err));
      }
    },

    clearScratchpad: async () => {
      const info = get().scratchpadSession;
      if (!info) return;
      set({ scratchpadClearing: true, error: null });
      try {
        await scratchpadClearSession(info.sessionId);
        useInteractive.getState().applyTodoClear(info.sessionId);
        configOptionsBySession.delete(info.sessionId);
        set((state) => {
          const { [info.sessionId]: _removed, ...restHistory } = state.resumedHistory;
          return {
            scratchpadSession: null,
            scratchpadConfigOptions: null,
            resumedHistory: restHistory,
          };
        });
        useSessions.setState((st) => {
          const { [info.sessionId]: _m, ...restMessages } = st.messages;
          return { messages: restMessages };
        });
      } catch (err) {
        setError(describeIpcError(err));
      } finally {
        set({ scratchpadClearing: false });
      }
    },

    promoteScratchpad: async () => {
      const info = get().scratchpadSession;
      if (!info) return null;
      set({ scratchpadPromoting: true, error: null });
      try {
        await chatPromoteScratchpadSession(info.sessionId);
        resumeToken += 1;
        markAttached(info.sessionId);
        set((state) => ({
          activeSessionId: info.sessionId,
          activeConfigOptions:
            state.scratchpadConfigOptions ??
            configOptionsBySession.get(info.sessionId) ??
            null,
          scratchpadOpen: false,
          scratchpadSession: null,
          scratchpadConfigOptions: null,
        }));
        const sessions = await chatListSessions().catch(() => get().sessions);
        set({ sessions });
        return info.sessionId;
      } catch (err) {
        setError(describeIpcError(err));
        return null;
      } finally {
        set({ scratchpadPromoting: false });
      }
    },

    clearActiveSession: () => {
      resumeToken += 1;
      set({
        activeSessionId: null,
        activeConfigOptions: null,
        scratchpadOpen: false,
      });
    },

    clearError: () => setError(null),
  };
});

// Pin live Chat sessions (attached listed chats, active selection, and Chat
// Scratchpad) against `releaseUnseenTranscripts` so switching Spaces or opening
// a coding session never evicts their live `useSessions.messages[id]` slice.
registerLiveTranscriptIdProvider(() => {
  const { attachedSessionIds, activeSessionId, scratchpadSession } =
    useChat.getState();
  const ids = [...attachedSessionIds];
  if (activeSessionId) ids.push(activeSessionId);
  if (scratchpadSession) ids.push(scratchpadSession.sessionId);
  return ids;
});
