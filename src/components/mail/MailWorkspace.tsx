import { useEffect } from "react";
import { useAppMode } from "../../store/appMode";
import { useMail } from "../../store/mail";
import { useMailAi } from "../../store/mailAi";
import { useSessions } from "../../store/sessions";
import { FloatingAssistantFab } from "../FloatingAssistantShell";
import MailActionToast from "./MailActionToast";
import MailComposer from "./MailComposer";
import MailReadingPane from "./MailReadingPane";
import MailSessionSidecar from "./MailSessionSidecar";
import MailThreadList from "./MailThreadList";
import UndoSendToast from "./UndoSendToast";

export default function MailWorkspace() {
  const composerOpen = useMail((s) => s.composerDraft !== null);
  const mailSidecarOpen = useAppMode((s) => s.mailSidecarOpen);
  const toggleMailSidecar = useAppMode((s) => s.toggleMailSidecar);
  const activeMailSessionId = useMailAi((s) => s.activeMailSessionId);
  const mailAssistantWorking = useSessions((s) =>
    activeMailSessionId ? Boolean(s.inTurn[activeMailSessionId]) : false,
  );

  // MOUNT-TIME REFRESH, not a `loadedOnce` gate.
  //
  // The four `mail:*` listeners moved to `MailEventBridge`, which `App` mounts
  // outside the mode/view ternary so a trip to Spaces or Settings no longer
  // unlistens them. This effect is the OTHER half of that fix. `loadedOnce` on its
  // own used to mean "nothing to do here", and that was already too coarse before
  // the move — with the listeners in this component, everything they missed is
  // missed for good. Now they keep the STORE current in the background, but two
  // gaps remain and only a re-read closes them: a push dropped in the window
  // between the two `listen` promises resolving, and anything the backend changed
  // without ever emitting for the active account. Re-applying the sync event re-reads
  // mailboxes, the current thread page and the open thread — the exact three things
  // this view renders — and it bails on its own if the payload's account is not the
  // active one, or if the user moved mailbox or thread while those reads were in
  // flight. `loadInitial()` stays the cold path: it is the only one that fetches
  // accounts, settings and the outbox, so the FIRST mount still takes it.
  useEffect(() => {
    const { loadedOnce, activeAccountId, loadInitial, applySyncEvent } =
      useMail.getState();
    if (loadedOnce && activeAccountId) {
      void applySyncEvent({
        accountId: activeAccountId,
        syncedAt: Date.now(),
      });
      return;
    }
    void loadInitial();
  }, []);

  return (
    <div
      data-testid="mail-workspace"
      className="flex min-h-0 min-w-0 flex-1 overflow-hidden"
    >
      <MailThreadList />
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        <MailReadingPane />
      </div>
      {composerOpen ? <MailComposer /> : null}
      {mailSidecarOpen ? (
        <MailSessionSidecar />
      ) : (
        <FloatingAssistantFab
          testId="mail-assistant-fab"
          label="Open Mail Assistant"
          title="Mail Assistant (⌘J)"
          working={mailAssistantWorking}
          onClick={toggleMailSidecar}
        />
      )}
      <MailActionToast />
      <UndoSendToast />
    </div>
  );
}
