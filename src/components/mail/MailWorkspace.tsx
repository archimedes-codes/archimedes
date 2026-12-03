import { useEffect } from "react";
import {
  listenMailAccountStatus,
  listenMailDraftReady,
  listenMailOutboxUpdated,
  listenMailSyncUpdated,
} from "../../lib/tauri";
import { useAppMode } from "../../store/appMode";
import { useMail } from "../../store/mail";
import MailComposer from "./MailComposer";
import MailReadingPane from "./MailReadingPane";
import MailSessionSidecar from "./MailSessionSidecar";
import MailThreadList from "./MailThreadList";
import UndoSendToast from "./UndoSendToast";

export default function MailWorkspace() {
  const composerOpen = useMail((s) => s.composerDraft !== null);
  const mailSidecarOpen = useAppMode((s) => s.mailSidecarOpen);

  useEffect(() => {
    if (!useMail.getState().loadedOnce) {
      void useMail.getState().loadInitial();
    }

    let disposed = false;
    const unlistenPromises: Array<Promise<() => void>> = [
      listenMailSyncUpdated((payload) => {
        if (!disposed) void useMail.getState().applySyncEvent(payload);
      }),
      listenMailAccountStatus((payload) => {
        if (!disposed) useMail.getState().applyAccountStatusEvent(payload);
      }),
      listenMailOutboxUpdated((payload) => {
        if (!disposed) useMail.getState().applyOutboxEvent(payload);
      }),
      listenMailDraftReady((payload) => {
        if (!disposed) useMail.getState().applyDraftReadyEvent(payload);
      }),
    ];

    return () => {
      disposed = true;
      for (const promise of unlistenPromises) {
        promise.then((unlisten) => unlisten()).catch(() => {});
      }
    };
  }, []);

  return (
    <div
      data-testid="mail-workspace"
      className="flex min-h-0 min-w-0 flex-1 overflow-hidden"
    >
      <MailThreadList />
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        <MailReadingPane />
        {composerOpen ? <MailComposer /> : null}
      </div>
      {mailSidecarOpen ? <MailSessionSidecar /> : null}
      <UndoSendToast />
    </div>
  );
}
