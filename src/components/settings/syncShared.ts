import { createContext } from "react";
import type { LeverStatus } from "@/lib/tauri";
import { describeIpcError } from "@/lib/ipcError";

/** Shared status for the sync cards; kept outside SyncSection to avoid a cycle. */
export const SyncStatusContext = createContext<{
  status: LeverStatus | null;
  refresh: () => Promise<void>;
}>({ status: null, refresh: async () => {} });

/** What a failed IPC call produced, already read off the wire. */
export interface IpcRefusal {
  kind: string | null;
  message: string;
}

/** Read `{kind, message}` off an `unknown` rejection, defensively. */
export function readRefusal(error: unknown): IpcRefusal {
  if (error !== null && typeof error === "object") {
    const record = error as Record<string, unknown>;
    const kind = record["kind"];
    const message = record["message"];
    return {
      kind: typeof kind === "string" ? kind : null,
      message:
        typeof message === "string" && message.length > 0
          ? message
          : describeIpcError(error),
    };
  }
  return { kind: null, message: describeIpcError(error) };
}
