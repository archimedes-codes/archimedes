import { useEffect } from "react";
import { Check, X } from "lucide-react";
import { useMail } from "../../store/mail";

const AUTO_DISMISS_MS = 2800;

export default function MailActionToast() {
  const notice = useMail((s) => s.actionNotice);
  const clearActionNotice = useMail((s) => s.clearActionNotice);

  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => {
      if (useMail.getState().actionNotice?.id === notice.id) {
        clearActionNotice();
      }
    }, AUTO_DISMISS_MS);
    return () => window.clearTimeout(timer);
  }, [notice, clearActionNotice]);

  if (!notice) return null;

  return (
    <div
      role="status"
      data-testid="mail-action-toast"
      className="fixed bottom-4 left-1/2 z-40 flex -translate-x-1/2 items-center gap-2 rounded-lg border border-border bg-card px-3 py-2 text-ui-sm text-foreground shadow-lg"
    >
      <Check className="size-3.5 shrink-0 text-brand" />
      <span>{notice.message}</span>
      <button
        type="button"
        aria-label="Dismiss notification"
        onClick={clearActionNotice}
        className="ml-1 flex size-5 items-center justify-center rounded text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
      >
        <X className="size-3" />
      </button>
    </div>
  );
}
