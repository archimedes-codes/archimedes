//! Persistence: the app's SQLite database (session history + message
//! transcripts) and the rows it stores.

mod batching;
mod db;

pub use batching::{BatchingPersistence, DEFAULT_FLUSH_INTERVAL};

pub use db::remote_task_sessions::RemoteTaskSessionRow;
pub use db::retention::WAL_TRUNCATE_THRESHOLD_BYTES;

pub use db::workflow_v2::{
    LoopStepVerdict, PullNextConfig, WorkflowActionInput, WorkflowActionRow, WorkflowEdgeInput,
    WorkflowEdgeRow, WorkflowGraphRow, WorkflowLoopRunRow, STOP_REASON_STOPPED,
};
pub use db::{
    apply_tenant_exclusions, apply_tenant_exclusions_by_cwd, artifact_record_id,
    fold_cwd_exclusions, lever_row_id, message_record_id, native_message_record_id,
    session_record_id, stage_record_id, task_record_id, workflow_action_record_id,
    workflow_edge_record_id, AdvanceAdvice, AdvanceVerdict, ApplyWrite, Artifact, ArtifactMeta,
    AutoGuards, BoardError, BoardRow, CardOfSession, ChainStop, ChatMemoryRow, ChatSessionRecord,
    Db, DbError, FieldPatch, HostToolError, LeverDirtyEntry, LeverMarker, LeverRow, MessageRow,
    MoveAuthor, MoveOutcome, MoveToolOutcome, ParkedRow, PrunedCounts, RecordKindError,
    ReplaceConflict, ReplaceOutcome, ReplaceRecord, SessionRecency, SessionRow, SpaceRow,
    SpaceSyncLink, StageRow, StageWithTasks, SyncPassGate, TaskAssistantSessionRecord,
    TaskCardView, TaskDetail, TaskNumberRow, TaskRow, TaskSessionRow, TenantFilter, WorkflowRunRow,
    DEFAULT_AUTO_CEILING_USD, DEFAULT_AUTO_MAX_STEPS, MAX_CLOSED_SUBAGENT_TRANSCRIPT_AGE,
    PARK_ATTEMPT_CAP, VACUUM_FREELIST_THRESHOLD_BYTES,
};

// The `reason` spellings, one hop closer to the one file outside `storage/` that needs
// them by name: `agent/host_tools/exec/session.rs` matches its sentence table on these
// instead of on literals copied from `db/advise.rs`. `pub(crate)`, because this is an
// internal wire vocabulary and not crate API — and EIGHT, not nine: `REASON_ADVANCED`
// needs no hop because no production arm of that table has to name it. See the
// `pub(crate) use` in `db/mod.rs` for the reason a const cannot be named without it.
pub(crate) use db::{
    REASON_ADVANCED_UNNAMED_EDGE, REASON_ALREADY_ADVANCED, REASON_COST_CEILING, REASON_MAX_STEPS,
    REASON_NOT_AUTOMATIC, REASON_NO_NEXT_STAGE, REASON_UNCLAIMED, REASON_UNLINKED,
};
