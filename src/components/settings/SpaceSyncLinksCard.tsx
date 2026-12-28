import { useCallback, useEffect, useState } from "react";
import type { ReactElement } from "react";
import { Link2, Copy } from "lucide-react";

import { leverListSpaceLinks, leverSetSpaceSyncKey, type SpaceSyncLink } from "@/lib/tauri";
import { describeIpcError } from "@/lib/ipcError";
import { useRemoteTarget } from "@/store/remoteTarget";
import { useCopyButton } from "@/hooks/useCopyButton";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { SettingsGroupCard } from "./primitives";

function SyncKeyRow({ link }: { link: SpaceSyncLink }): ReactElement {
  const { copied, copy } = useCopyButton(link.syncKey);
  return (
    <div className="mt-1 flex items-center gap-2 text-xs text-muted-foreground">
      <span className="break-all">{link.syncKey}</span>
      {link.isWorktree ? <span>Worktree</span> : null}
      <Button
        size="icon-xs"
        variant="ghost"
        aria-label={`Copy sync key for ${link.spacePath}`}
        title={copied ? "Copied" : "Copy sync key"}
        onClick={copy}
      >
        <Copy className="size-3.5" aria-hidden="true" />
      </Button>
    </div>
  );
}

export default function SpaceSyncLinksCard(): ReactElement | null {
  const isRemote = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  const [links, setLinks] = useState<SpaceSyncLink[]>([]);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      setLinks(await leverListSpaceLinks());
      setError(null);
    } catch (cause) {
      setError(describeIpcError(cause));
    }
  }, []);

  useEffect(() => {
    if (isRemote) return;
    void refresh();
  }, [isRemote, refresh]);

  const save = async (link: SpaceSyncLink) => {
    try {
      await leverSetSpaceSyncKey(link.spacePath, draft);
      setEditing(null);
      await refresh();
    } catch (cause) {
      setError(describeIpcError(cause));
    }
  };

  if (isRemote || (links.length === 0 && !error)) return null;

  return (
    <SettingsGroupCard>
      <div className="space-y-3 px-5 py-4" data-testid="space-sync-links-card">
        <div className="flex items-center gap-2 text-sm font-medium">
          <Link2 className="h-4 w-4" aria-hidden="true" />
          Space sync links
        </div>
        {error ? <div className="text-sm text-destructive">{error}</div> : null}
        {links.length === 0 && !error ? (
          <div className="text-sm text-muted-foreground">No synced Spaces yet.</div>
        ) : null}
        {links.map((link) => (
          <div key={link.spacePath} className="space-y-2 border-t border-border pt-3">
            <div className="min-w-0">
              <div className="truncate text-sm">{link.spacePath}</div>
              <SyncKeyRow link={link} />
            </div>
            {editing === link.spacePath ? (
              <div className="flex gap-2">
                <Input
                  aria-label={`Sync key for ${link.spacePath}`}
                  value={draft}
                  onChange={(event) => setDraft(event.target.value)}
                />
                <Button size="sm" onClick={() => void save(link)}>Save</Button>
                <Button size="sm" variant="ghost" onClick={() => setEditing(null)}>Cancel</Button>
              </div>
            ) : (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setEditing(link.spacePath);
                  setDraft(link.syncKey);
                }}
              >
                Edit link
              </Button>
            )}
          </div>
        ))}
      </div>
    </SettingsGroupCard>
  );
}
