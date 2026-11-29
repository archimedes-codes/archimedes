/** The slug of the **Archive stage** — the ONE slug a board may key off (ADR 0124). The Rust
 *  mirror is `ARCHIVE_SLUG` in `src-tauri/src/storage/db/archive.rs`. There is deliberately no
 *  cross-language source-text pin: `src/lib/ipc/events.test.ts:16-24` records that shape as
 *  retired. Each side pins its own literal, and a second slug-keyed fixture needs a new ADR. */
export const ARCHIVE_STAGE_SLUG = "archive";
