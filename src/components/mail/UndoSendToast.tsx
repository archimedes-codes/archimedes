import { useEffect, useState } from "react";
import { RotateCcw } from "lucide-react";
import { useMail } from "../../store/mail";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";

export default function UndoSendToast() {
  const outbox = useMail((s) => s.outbox);
  const cancelSend = useMail((s) => s.cancelSend);

  const queued = outbox.filter((entry) => entry.status === "queued");
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    if (queued.length === 0) return;
    setNowMs(Date.now());
    const interval = window.setInterval(() => {
      setNowMs(Date.now());
    }, 500);
    return () => window.clearInterval(interval);
  }, [queued.length]);

  if (queued.length === 0) return null;

  return (
    <div
      data-testid="undo-send-toast"
      role="status"
      aria-live="polite"
      className="fixed right-4 bottom-4 z-50 flex flex-col gap-2"
    >
      {queued.map((entry) => {
        const secsLeft = Math.max(
          0,
          Math.ceil((entry.sendAtMs - nowMs) / 1000),
        );
        return (
          <div
            key={entry.id}
            className="flex items-center gap-3 rounded-lg border border-popover-border bg-popover px-3 py-2 text-popover-foreground shadow-md"
          >
            <div className="flex min-w-0 flex-col">
              <span className="truncate text-ui-sm font-medium text-foreground">
                Sending to {entry.toSummary}
              </span>
              <MutedCaption className="truncate">
                {entry.subject || "(no subject)"} · {secsLeft}s
              </MutedCaption>
            </div>
            <Button
              type="button"
              variant="outline"
              size="xs"
              onClick={() => void cancelSend(entry.id)}
            >
              <RotateCcw className="size-3" />
              Undo
            </Button>
          </div>
        );
      })}
    </div>
  );
}
