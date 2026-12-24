export const STALE_TARGET_RESUME_MESSAGE =
  "The target changed while this session was resuming; retry after selecting the session again.";

export class StaleTargetResumeError extends Error {
  constructor() {
    super(STALE_TARGET_RESUME_MESSAGE);
    this.name = "StaleTargetResumeError";
  }
}
