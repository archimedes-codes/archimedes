/**
 * The remote-switcher controller surface (Task 4's Rust half, `commands/remote.rs`):
 * list the discoverable targets, read the active target, connect to one, and
 * disconnect back to Local.
 *
 * NOTHING outside `src/lib/tauri/` imports this file — `src/lib/tauri.ts` is the
 * only public surface, and `src/lib/tauriBarrel.test.ts` enforces it. The reason
 * is the test seam: many test files `vi.mock("@/lib/tauri")` BY MODULE PATH, and
 * a direct import here would silently escape every one of those mocks (green,
 * and hitting real IPC). Read the barrel's header before adding an import.
 *
 * THE WIRE SHAPES live HERE and not in `src/lib/tauri/types.ts`, and that is a
 * DELIBERATE DEVIATION from the house pattern, not an oversight:
 * `types.ts` is baselined at its ledger row with ZERO headroom
 * (`scripts/file-size-baseline.txt` — 703 code lines), and the size ratchet
 * refuses `measured_count > baseline_count`, so an interface added there would
 * redden the gate. The `lever.ts` module records the same deviation for its own
 * pair of outcome types; this module follows that precedent. The DTOs are
 * declared here, re-exported through the barrel, and pinned by
 * `tauriBarrel.test.ts`'s `TAURI_PUBLIC_API` list (TYPE-ONLY — they vanish at
 * runtime, so they never enter `TAURI_RUNTIME_API`).
 *
 * Arg keys are camelCase on the wire (Tauri maps them to the snake_case Rust
 * parameters); the DTO fields are camelCase too, matching the Rust
 * `#[serde(rename_all = "camelCase")]` on `RemoteTargetSummary`,
 * `RemoteTargetList` and `ActiveTargetInfo`.
 */

import { invoke } from "@tauri-apps/api/core";


// ---------------------------------------------------------------------------
// DTO types (declared here — see the module header for why not `types.ts`)
// ---------------------------------------------------------------------------

/** One target the control plane can address, mirroring the Rust
 *  `RemoteTargetSummary` (`lever/remote/controller.rs`). */
export interface RemoteTargetSummary {
  /** The target's device id on lever. */
  deviceId: string;
  /** The target's human-supplied name. */
  name: string;
  /** The LAN addresses the target listens on, `ip:port` (IPv6 bracketed). */
  lanAddrs: string[];
  /** The target's presence-beat `will` (e.g. `offline`). */
  will: string;
  /** When the target's presence expires, RFC 3339. */
  expiresAt: string;
  /** Lever's versioned SHA-256 SPKI pin, or absent for an older Target. */
  tlsSpkiPinSha256?: string;
  /** Whether this row is THIS install's own device (Rust filters self out). */
  isSelf: boolean;
}

/** The `remote_list_targets` answer: every target the control plane knows
 *  about, self filtered out. */
export interface RemoteTargetList {
  targets: RemoteTargetSummary[];
}

/** The `remote_get_active_target` answer: whether a remote target is
 *  connected, and its summary when it is. */
export interface ActiveTargetInfo {
  /** Whether a remote target is connected. */
  isRemote: boolean;
  /** The connected target's summary, when Remote. */
  target: RemoteTargetSummary | null;
}

/** The `remote-target-disconnected` event payload: the SSE stream to the
 *  connected target dropped or errored, and Rust has flipped the ActiveTarget
 *  state back to Local. Mirrors the `serde_json::json!` the reader emits in
 *  `lever/remote/controller.rs`'s `read_sse_stream`. */
export interface RemoteTargetDisconnectedPayload {
  /** The device id of the target that dropped. */
  deviceId: string;
  /** Why the stream ended (`stream ended` / `stream error: …`). */
  reason: string;
}


// ---------------------------------------------------------------------------
// Commands (invoke)
// ---------------------------------------------------------------------------

/** List every target the control plane knows about, self filtered out.
 *
 *  The command NAME and the DTO shape are the wire contract; the command's
 *  literal `invoke("remote_list_targets")` is what
 *  `scripts/check-commands.sh` counts as that command's consumer. */
export async function remoteListTargets(): Promise<RemoteTargetList> {
  return invoke<RemoteTargetList>("remote_list_targets");
}


/** The currently connected target, if any (`isRemote: false` ⇒ Local). */
export async function remoteGetActiveTarget(): Promise<ActiveTargetInfo> {
  return invoke<ActiveTargetInfo>("remote_get_active_target");
}


/** Connect to a target by device id.
 *
 *  The Rust command looks the target up in the discovery results, dials its
 *  LAN addresses in preference order, and flips the ActiveTarget state to
 *  Remote on success; every proxied command then forwards to the target.
 *  `lanAddr` is the preferred candidate the caller picked (the first reachable
 *  entry of the summary's `lanAddrs`), and Rust re-resolves the full ordered
 *  candidate list itself — the arg is the caller's intent, not a dial override.
 *  A rejection is the `RemoteError` envelope (`{kind: "remote", message}`), so
 *  the caller catches it and surfaces `describeIpcError(err)`. */
export async function remoteConnect(
  deviceId: string,
  lanAddr: string,
): Promise<void> {
  return invoke("remote_connect", { deviceId, lanAddr });
}


/** Disconnect from the remote target and reset to Local. */
export async function remoteDisconnect(): Promise<void> {
  return invoke("remote_disconnect");
}
