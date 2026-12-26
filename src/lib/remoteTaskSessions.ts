import type { RemoteTaskSession } from "./tauri";

/** A dispatch failure with the identity of the target the person selected. */
export interface RemoteDispatchFailure extends Error {
  kind: string;
  deviceId: string;
  deviceName: string;
  taskId: string;
  spacePath: string;
}

export function isRemoteDispatchFailure(
  error: unknown,
): error is RemoteDispatchFailure {
  if (error === null || typeof error !== "object") return false;
  const failure = error as Partial<RemoteDispatchFailure>;
  return (
    typeof failure.kind === "string" &&
    typeof failure.message === "string" &&
    typeof failure.deviceId === "string" &&
    typeof failure.deviceName === "string" &&
    typeof failure.taskId === "string" &&
    typeof failure.spacePath === "string" &&
    error instanceof Error
  );
}

export function remoteDispatchFailureMessage(
  failure: RemoteDispatchFailure,
): string {
  if (failure.kind === "remote_space_unmapped") {
    return `This Space is not linked on ${failure.deviceName}. Open the folder on ${failure.deviceName} and link its sync key in Settings → Sync.`;
  }
  return `Could not start this task on ${failure.deviceName}: ${failure.message}`;
}

/** Remote links whose sessions can still be opened from the UI.
 *
 *  A settled or stalled session is still a session on the target machine; `closed`
 *  is historical metadata. Unknown statuses are not exposed as live actions.
 */
export function isRemoteSessionOpenable(
  session: Pick<RemoteTaskSession, "status">,
): boolean {
  return (
    session.status === "running" ||
    session.status === "settled" ||
    session.status === "stalled"
  );
}

export function isRemoteSessionRunning(
  session: Pick<RemoteTaskSession, "status">,
): boolean {
  return session.status === "running";
}

function keyOf(session: RemoteTaskSession): string {
  return `${session.taskId}\u0000${session.deviceId}\u0000${session.sessionId}`;
}

/** Merge fetched rows with dispatch-returned rows that have not reached the local
 *  database yet. An override wins only while it is newer; once the database answers
 *  with the same row at the same or a newer timestamp, the database wins.
 */
export function mergeRemoteSessionRows(
  fetched: readonly RemoteTaskSession[],
  overrides: readonly RemoteTaskSession[],
): RemoteTaskSession[] {
  const rows = [...fetched];
  for (const override of overrides) {
    const index = rows.findIndex((row) => keyOf(row) === keyOf(override));
    if (index < 0) {
      rows.push(override);
    } else if (override.updatedAt > rows[index]!.updatedAt) {
      rows[index] = override;
    }
  }
  return rows;
}
