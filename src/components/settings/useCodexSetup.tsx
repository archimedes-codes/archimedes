import { useEffect, useRef, useState } from "react";
import { prepareCodex, type AppSettings, type ExternalHarnessConfig } from "@/lib/tauri";
import { Field, TextField } from "./controls";
import { Button } from "@/components/ui/button";

export const CODEX_ID = "codex-acp";

export function isManagedCodex(harness: ExternalHarnessConfig): boolean {
  return !!harness.env?.CODEX_PATH && /[/\\]codex-acp\.mjs$/.test(harness.args[0] ?? "");
}

// The pinned CLI is a sibling of the adapter under bin/ on every platform.
function installedCli(harness: ExternalHarnessConfig): string {
  const adapter = harness.args[0];
  const base = adapter.slice(0, -"codex-acp.mjs".length);
  return base + (base.endsWith("\\") ? "bin\\codex.exe" : "bin/codex");
}

export function CodexPathField({ harness, onUpdate }: {
  harness: ExternalHarnessConfig;
  onUpdate: (patch: Partial<ExternalHarnessConfig>) => void;
}) {
  const bundled = installedCli(harness);
  return (
    <Field label="Codex executable override (optional)">
      <TextField
        ariaLabel="Codex executable override"
        value={harness.env.CODEX_PATH === bundled ? "" : harness.env.CODEX_PATH}
        placeholder="Use the Archimedes installation"
        onCommit={path => onUpdate({ env: { ...harness.env, CODEX_PATH: path.trim() || bundled } })}
      />
    </Field>
  );
}

interface Options {
  harnesses: ExternalHarnessConfig[];
  onSave: (patch: Partial<AppSettings>, onSaved?: (ok: boolean) => void) => void;
  onRefresh: (id: string) => Promise<void>;
  select?: (index: number) => void;
}

// Setup can outlive the render that started it. Merge into the latest settings
// and never recreate a connection the user removed during a download.
export function useCodexSetup(options: Options) {
  const current = useRef<Options | null>(options);
  useEffect(() => {
    current.current = options;
    return () => { current.current = null; };
  });
  const [stage, setStage] = useState("");
  const [error, setError] = useState("");
  const busy = stage !== "";

  async function start(existing?: ExternalHarnessConfig) {
    if (busy) return;
    setError("");
    setStage("Preparing Codex…");
    try {
      const runtime = await prepareCodex((step) => setStage(
        step === "login" ? "Finish signing in to Codex in your browser." : `Installing ${step}…`,
      ));
      const live = current.current;
      if (!live) return;
      const id = existing?.id ?? CODEX_ID;
      const index = live.harnesses.findIndex(h => h.id === id);
      if (existing ? index < 0 : index >= 0) return;
      const next = [...live.harnesses];
      if (existing) {
        const previous = next[index];
        if (!isManagedCodex(previous)) return;
        next[index] = {
          ...previous, command: runtime.command, args: runtime.args,
          env: previous.env.CODEX_PATH === installedCli(previous)
            ? { ...previous.env, ...runtime.env }
            : previous.env,
        };
      } else {
        next.push(runtime);
      }
      live.onSave({ externalHarnesses: next }, (saved) => {
        if (saved) void live.onRefresh(id);
        else setError("Could not save the Codex connection.");
      });
      if (!existing) live.select?.(next.length - 1);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setStage("");
    }
  }

  return {
    busy,
    add: () => void start(),
    notice: stage ? <p role="status">{stage}</p> :
      error ? <p role="alert" className="text-destructive">{error}</p> : null,
    manage: (harness: ExternalHarnessConfig) => isManagedCodex(harness) ? (
      <Button type="button" variant="outline" disabled={busy} onClick={() => void start(harness)}>
        Update or sign in to Codex
      </Button>
    ) : null,
  };
}
