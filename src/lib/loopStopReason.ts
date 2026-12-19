/** The `stop_reason` spelling for a loop a PERSON stopped — the ONE string both sides
 *  of the loop-run boundary key off. The Rust mirror is `STOP_REASON_STOPPED` in
 *  `src-tauri/src/storage/db/workflow_v2_loop.rs`, and the two are deliberately NOT
 *  source-text pinned: `src/lib/ipc/events.test.ts:16-24` records that shape as retired,
 *  and `ARCHIVE_STAGE_SLUG` in `./archiveStage.ts` is the precedent for a single
 *  cross-language constant living as one literal per side with a comment naming the
 *  other. Each side pins its own literal.
 *
 *  WHY THE SPELLING IS LOAD-BEARING AND NOT DECORATIVE: `close_workflow_loop` sets
 *  `workflow_loop_runs.stopped_by_user` from this exact string, and that column is what
 *  makes `step_workflow_loop` REFUSE to open a fresh run after a stop. A rename on one
 *  side therefore does not merely change a transcript word — it turns "Stop loop" back
 *  into a stop that the next Pull next step resumes past.
 *
 *  It is ALSO the sentence key on the TypeScript side: `stopSentenceFor` in
 *  `src/store/workflowV2Runtime.ts` names this reason in the transcript, so one literal
 *  answers both "did a person stop it" and "what do we say about it". */
export const LOOP_STOP_REASON_STOPPED = "stopped";