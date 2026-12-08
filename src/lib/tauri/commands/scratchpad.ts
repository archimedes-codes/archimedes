/**
 * Persistent per-Space Scratchpad session commands.
 *
 * THREE commands, and `scratchpadEnsureSession` is one of them rather than an
 * addition beside a `scratchpadStartSession`: the Rust verb both ATTACHES an
 * existing session for the Space and STARTS a fresh one, so "start" would be a lie
 * on the wire and a second name would invite a caller that skips the fresh-start
 * fallback. Renamed in lockstep with `lib.rs`'s `generate_handler!` entry, because
 * `scripts/check-commands.sh` requires registered-and-consumed in both directions.
 */

import { invoke } from "@tauri-apps/api/core";
import type { SessionInfo } from "../types";

export async function scratchpadEnsureSession(
  spacePath: string,
): Promise<SessionInfo> {
  return invoke<SessionInfo>("scratchpad_ensure_session", { spacePath });
}

export async function scratchpadClearSession(sessionId: string): Promise<void> {
  return invoke<void>("scratchpad_clear_session", { sessionId });
}

export async function scratchpadPromoteSession(
  sessionId: string,
): Promise<string> {
  return invoke<string>("scratchpad_promote_session", { sessionId });
}