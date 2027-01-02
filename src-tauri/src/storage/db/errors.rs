//! Error types and patch primitives shared across the `storage/db` siblings:
//! [`DbError`], [`HostToolError`], [`FieldPatch`], and [`BoardError`].

use archimedes_codes_harness::seams::StoreError;

/// Errors surfaced by the persistence layer.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

impl From<DbError> for StoreError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::Sqlite(inner) => {
                StoreError::Io(std::io::Error::other(format!("sqlite error: {inner}")))
            }
            DbError::Io(e) => StoreError::Io(e),
            DbError::Json(e) => StoreError::Json(e),
        }
    }
}

/// The error a board/artifact HOST TOOL answers with (ADR 0102 / issue #183 D1).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HostToolError {
    /// The call named a card (or a Space, or a Stage) that is not there.
    #[error("{message}")]
    NotFound { message: String },
    /// The call was well-formed and still not admissible: a key outside the artifact
    /// grammar, a markdown over the size cap, a title that cleans to nothing, a slug
    /// no column answers to.
    #[error("{message}")]
    Invalid { message: String },
    /// The storage layer itself failed — including a board call still running at the
    /// deadline, and a blocking task that died mid-call.
    #[error("{message}")]
    Io { message: String },
}

impl From<DbError> for HostToolError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::Sqlite(inner) => HostToolError::Io {
                message: format!("sqlite error: {inner}"),
            },
            DbError::Io(e) => HostToolError::Io {
                message: e.to_string(),
            },
            DbError::Json(e) => HostToolError::Invalid {
                message: e.to_string(),
            },
        }
    }
}

/// One field of a patch: leave it, write this value, or clear it to NULL.
pub enum FieldPatch<'a> {
    /// Do not touch the column.
    Keep,
    /// Write this value.
    Set(&'a str),
    /// Write NULL.
    Clear,
}

impl<'a> FieldPatch<'a> {
    /// Which of the three states this is, as the SQL `CASE` discriminant:
    /// `0 = Keep`, `1 = Set`, `2 = Clear`.
    pub(super) fn mode(&self) -> i64 {
        match self {
            FieldPatch::Keep => 0,
            FieldPatch::Set(_) => 1,
            FieldPatch::Clear => 2,
        }
    }

    /// The value to bind, or `""` when the mode will not read it.
    pub(super) fn value(&self) -> &'a str {
        match self {
            FieldPatch::Set(s) => s,
            FieldPatch::Keep | FieldPatch::Clear => "",
        }
    }
}

/// Why a Task-board write was refused.
#[derive(Debug, thiserror::Error)]
pub enum BoardError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// No `tasks` row with this id.
    #[error("no task with id {0}")]
    MissingTask(String),

    /// No `stages` row for this `(space_path, slug)`.
    #[error("no stage {wanted} in this space (valid stages: {available})")]
    MissingStage { wanted: String, available: String },

    /// `delete_stage` refuses while the Stage holds cards.
    #[error(
        "stage {slug} has {count} card(s) — delete or move them first (valid stages: {available})"
    )]
    StageNotEmpty {
        slug: String,
        count: i64,
        available: String,
    },

    /// A `delete_stage` cascade rewrote every card in the column being deleted, and
    /// the record id the cascade built is over lever's 256-byte bound — so the row
    /// has no address the push can use, and the writer parks it rather than dropping
    /// an edit. Ordinary data at these sizes: `space_path` is an absolute path.
    #[error("a lever record id could not be built for this row (over lever's 256-byte bound)")]
    MissingRecordId,

    /// `delete_stage` refuses while another Stage's `next_slugs` names this one.
    #[error(
        "stage {slug} cannot be deleted — another stage's transitions lead here ({referrers})"
    )]
    StageReferenced { slug: String, referrers: String },

    /// `delete_stage` refuses the last column.
    #[error("stage {slug} is this space's last column and cannot be deleted")]
    LastStage { slug: String },

    /// `delete_stage` refuses the Archive slug (ADR 0124).
    #[error(
        "stage {slug} is the Archive and cannot be deleted — it is a fixture column (ADR 0124)"
    )]
    ArchiveUndeletable { slug: String },

    /// `create_stage` refuses a slug collision rather than suffixing it.
    #[error("a stage with slug {slug} already exists in this space (valid slugs: {available})")]
    StageSlugTaken { slug: String, available: String },

    /// `create_stage` refuses a label that derives no slug at all.
    #[error("cannot create a stage with an empty slug")]
    EmptyStageSlug,

    /// ADR 0099's Strict-workflow gate.
    #[error("cannot move to {to} from {from} — allowed: {allowed}")]
    StrictMoveRefused {
        from: String,
        to: String,
        allowed: String,
    },

    /// D7's forward gate for a model's `move_task`.
    #[error(
        "cannot move {task_id} forward from {from} to {to}: forward moves go through `mark_session_done`, \
         which flags the Session and advances the card. Call `mark_session_done` when the work is finished \
         and a person should look at it; move backward or sideways with this verb."
    )]
    ForwardMoveRefused {
        task_id: String,
        from: String,
        to: String,
    },

    /// ADR 0124's Archive gate for a model's `move_task`.
    #[error("cannot move {task_id} to {to}: only a person may move a card into the Archive")]
    ArchiveMoveRefused { task_id: String, to: String },

    /// `set_stage_next` refuses a slug equal to its own origin.
    #[error("stage {slug} cannot lead to itself")]
    SelfLoop { slug: String },

    /// `set_stage_next` refuses an outcome list whose length differs from `next_slugs`.
    #[error(
        "stage {slug} got {outcomes} edge label(s) for {slugs} edge(s) — \
         next_outcomes must have EXACTLY one entry per next_slugs entry, \
         using null for an edge that carries no label"
    )]
    EdgeOutcomeCount {
        slug: String,
        slugs: usize,
        outcomes: usize,
    },

    /// `write_artifact` refuses a key outside `[a-z0-9][a-z0-9-]{0,39}`.
    #[error("artifact key `{key}` is not [a-z0-9][a-z0-9-]{{0,39}}")]
    BadArtifactKey { key: String },

    /// `write_artifact` refuses a markdown over [`super::Db::MAX_ARTIFACT_MARKDOWN_BYTES`].
    #[error("artifact is {size} bytes, which exceeds the {max} bytes (256 KB) limit")]
    ArtifactTooLarge { size: usize, max: usize },

    /// `create_task` / `edit_task` refuse a title that cleans to nothing.
    #[error("task title is empty after trimming")]
    EmptyTitle,

    /// `set_task_tags` refuses a tag outside `[a-z0-9][a-z0-9-]{0,39}` — a tag
    /// is a KEY, so the rule REFUSES and never cleans (the same rule
    /// `BadArtifactKey` states for artifact keys). The sentence is mirrored
    /// byte-identically by the `TasksError` fold in
    /// `agent/board_error_map.rs` — that file's own rule: "the wire message is
    /// written HERE, in one place".
    #[error("tag {tag:?} is not a tag — lowercase a-z, digits and hyphens, 1-40 characters")]
    BadTaskTag { tag: String },

    #[error("{0}")]
    InvalidWorkflow(String),
}

impl From<BoardError> for HostToolError {
    fn from(e: BoardError) -> Self {
        let sentence = e.to_string();
        match e {
            BoardError::MissingTask(_) => HostToolError::NotFound { message: sentence },
            BoardError::Sqlite(_) => HostToolError::Io { message: sentence },
            BoardError::BadArtifactKey { .. }
            | BoardError::ArtifactTooLarge { .. }
            | BoardError::EmptyTitle
            | BoardError::MissingStage { .. }
            | BoardError::StrictMoveRefused { .. }
            | BoardError::ForwardMoveRefused { .. }
            | BoardError::StageNotEmpty { .. }
            | BoardError::StageReferenced { .. }
            | BoardError::LastStage { .. }
            | BoardError::ArchiveUndeletable { .. }
            | BoardError::ArchiveMoveRefused { .. }
            | BoardError::StageSlugTaken { .. }
            | BoardError::EmptyStageSlug
            | BoardError::SelfLoop { .. }
            | BoardError::EdgeOutcomeCount { .. }
            | BoardError::BadTaskTag { .. }
            | BoardError::InvalidWorkflow(_)
            // The sync marker's own refusal: a row whose record id could not be built
            // is a POLICY answer ("this row has no address"), not an I/O one, so it
            // rides `Invalid` beside the other refusals rather than `Io`.
            | BoardError::MissingRecordId => HostToolError::Invalid { message: sentence },
        }
    }
}
