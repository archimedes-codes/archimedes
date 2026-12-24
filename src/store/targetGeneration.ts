/** Monotonic target operation token shared by every target-scoped async read.
 *
 * The token lives in its own module so the session, chat and target stores do
 * not form an import cycle. A target switch installs a new generation before it
 * resets stores; an async IPC result is applied only while its captured
 * generation is still current.
 */

let targetGeneration = 0;

/** Start a new target operation and return its generation. */
export function nextTargetGeneration(): number {
  targetGeneration += 1;
  return targetGeneration;
}

/** Whether an async result belongs to the currently selected target. */
export function isCurrentTargetGeneration(generation: number): boolean {
  return generation === targetGeneration;
}

/** Read the current target-operation generation for stale-result guards. */
export function currentTargetGeneration(): number {
  return targetGeneration;
}

/** Test-only reset; production target switches use `nextTargetGeneration`. */
export function resetTargetGenerationForTests(): void {
  targetGeneration = 0;
}
