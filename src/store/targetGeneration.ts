/** Monotonic target generation, operation, and target identity tokens.
 *
 * A target generation changes only when target-scoped state is reset. A connect
 * or disconnect attempt is an operation, not necessarily a target change: a
 * failed connect leaves the previous target and its pending IPC in place. The
 * operation token serializes switch attempts so late results cannot install
 * state over a newer attempt, and lets launch code block work while a switch
 * is pending without invalidating Chat on a failed connect.
 */

let targetGeneration = 0;
let targetOperation = 0;
let targetIdentity = "local";
const targetIdentityListeners = new Set<(identity: string) => void>();

/** Advance the operation token without invalidating target-scoped work. */
export function nextTargetOperation(): number {
  targetOperation += 1;
  return targetOperation;
}

/** Read the current target-operation token. */
export function currentTargetOperation(): number {
  return targetOperation;
}

/** Whether an operation result still belongs to the latest operation. */
export function isCurrentTargetOperation(operation: number): boolean {
  return operation === targetOperation;
}

/** Start a new target operation and invalidate older target-scoped work. */
export function nextTargetGeneration(): number {
  targetGeneration += 1;
  targetOperation += 1;
  return targetGeneration;
}

/** Advance the generation when target-scoped state is reset. */
export function advanceTargetGeneration(): number {
  targetGeneration += 1;
  return targetGeneration;
}

/** Whether an async result belongs to the currently selected target. */
export function isCurrentTargetGeneration(generation: number): boolean {
  return generation === targetGeneration;
}

/** Read the current target generation for stale-result guards. */
export function currentTargetGeneration(): number {
  return targetGeneration;
}

/** Stable identity of the target that owns target-scoped IPC and database rows. */
export function currentTargetIdentity(): string {
  return targetIdentity;
}

/** Publish a target identity change to cleanup code without importing a store. */
export function setTargetIdentity(identity: string): void {
  targetIdentity = identity;
  for (const listener of targetIdentityListeners) listener(identity);
}

/** Observe target identity changes for deferred, target-owned cleanup. */
export function subscribeTargetIdentity(
  listener: (identity: string) => void,
): () => void {
  targetIdentityListeners.add(listener);
  return () => targetIdentityListeners.delete(listener);
}

/** Test-only reset; production target switches use the operation/generation helpers. */
export function resetTargetGenerationForTests(): void {
  targetGeneration = 0;
  targetOperation = 0;
  targetIdentity = "local";
}
