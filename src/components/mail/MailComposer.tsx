import { useEffect, useRef, useState } from "react";
import { Paperclip, Send, Sparkles, X } from "lucide-react";
import type { DraftInput, EmailAddress } from "../../lib/tauri";
import { useMail } from "../../store/mail";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui/select";
import { Textarea } from "../ui/textarea";

function formatAddressesForInput(addresses: EmailAddress[]): string {
  return addresses
    .map((a) => (a.name?.trim() ? `${a.name.trim()} <${a.email}>` : a.email))
    .join(", ");
}

function parseAddressInput(raw: string): EmailAddress[] {
  return raw
    .split(/[,;]/)
    .map((part) => part.trim())
    .filter(Boolean)
    .map((entry) => {
      const match = entry.match(/^(.*)<([^>]+)>$/);
      if (match) {
        const name = match[1]?.trim() || null;
        const email = match[2]?.trim() || "";
        return { name, email };
      }
      return { name: null, email: entry };
    })
    .filter((addr) => addr.email.length > 0);
}

export default function MailComposer() {
  const composerDraft = useMail((s) => s.composerDraft);
  const draftAgentNotice = useMail((s) => s.draftAgentNotice);
  const composerSeed = useMail((s) => s.composerSeed);
  const identities = useMail((s) => s.identities);
  const closeComposer = useMail((s) => s.closeComposer);
  const discardDraft = useMail((s) => s.discardDraft);
  const saveDraft = useMail((s) => s.saveDraft);
  const queueSend = useMail((s) => s.queueSend);

  const [identityId, setIdentityId] = useState<string>(
    composerDraft?.identityId ?? identities[0]?.id ?? "",
  );
  const [toText, setToText] = useState(
    composerDraft ? formatAddressesForInput(composerDraft.to) : "",
  );
  const [ccText, setCcText] = useState(
    composerDraft ? formatAddressesForInput(composerDraft.cc) : "",
  );
  const [bccText, setBccText] = useState(
    composerDraft ? formatAddressesForInput(composerDraft.bcc) : "",
  );
  const [showCcBcc, setShowCcBcc] = useState(
    Boolean(composerDraft && (composerDraft.cc.length > 0 || composerDraft.bcc.length > 0)),
  );
  const [subject, setSubject] = useState(composerDraft?.subject ?? "");
  const [body, setBody] = useState(composerDraft?.textBody ?? "");
  const [attachments, setAttachments] = useState<string[]>(
    composerDraft?.attachmentBlobIds ?? [],
  );
  // The confirm step for the destructive button. `draftId` is set as soon as
  // autosave runs, so "Discard" usually means "delete a real message from my
  // Fastmail Drafts" — irreversible, and not something an unlabelled single click
  // should do. Reset whenever a different composer is mounted.
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const [saveState, setSaveState] = useState<"idle" | "saving" | "saved">("idle");
  const [sending, setSending] = useState(false);

  const dirtyRef = useRef(false);
  const syncedKeyRef = useRef<string>("");
  // The HTML part the composer is still entitled to send, and the exact body text
  // it describes. See `buildDraftPayload` for why the pair is the whole rule.
  const htmlVouchRef = useRef<{ html: string | null; text: string } | null>(null);

  // Re-sync local fields when a distinct draft is opened (e.g., new compose or agent draft-ready).
  //
  // Deliberately NOT keyed on composerDraft.draftId (nor threadId): the first
  // autosave of a new draft mints a real JMAP id, and a key that embedded it
  // would flip `new:` → `M_123` ~1.2s after the first keystroke, firing this
  // effect and overwriting the To/Subject/body the user is mid-way through
  // typing. `composerSeed` is bumped only where a genuinely different draft is
  // installed — openComposer (new compose, reply, and wave 6's editDraft) and
  // applyDraftReadyEvent — and `draftAgentNotice` stays in the key as the
  // agent-draft discriminator, so a real draft switch still re-seeds.
  const draftKey = composerDraft
    ? `${composerSeed}:${composerDraft.inReplyTo ?? ""}:${draftAgentNotice ? "agent" : "user"}`
    : "";

  useEffect(() => {
    if (!composerDraft) return;
    if (syncedKeyRef.current === draftKey) return;
    syncedKeyRef.current = draftKey;
    dirtyRef.current = false;
    // The installed draft's HTML part is vouched for exactly as long as the body
    // text it arrived with is the body text on screen.
    htmlVouchRef.current = composerDraft.htmlBody
      ? { html: composerDraft.htmlBody, text: composerDraft.textBody }
      : null;
    setIdentityId(composerDraft.identityId ?? identities[0]?.id ?? "");
    setToText(formatAddressesForInput(composerDraft.to));
    setCcText(formatAddressesForInput(composerDraft.cc));
    setBccText(formatAddressesForInput(composerDraft.bcc));
    setShowCcBcc(composerDraft.cc.length > 0 || composerDraft.bcc.length > 0);
    setSubject(composerDraft.subject);
    setBody(composerDraft.textBody);
    setAttachments(composerDraft.attachmentBlobIds);
    setSaveState("idle");
    setConfirmDiscard(false);
  }, [composerDraft, draftKey, identities]);

  const buildDraftPayload = (): DraftInput | null => {
    const current = useMail.getState().composerDraft;
    if (!current) return null;
    return {
      ...current,
      identityId: identityId || identities[0]?.id || null,
      to: parseAddressInput(toText),
      cc: parseAddressInput(ccText),
      bcc: parseAddressInput(bccText),
      subject,
      textBody: body,
      // FIX 4 (thread `PRRT_kwDOUl7Qls6_Xhlb`): the `text/html` part may not
      // outlive the text it describes.
      //
      // `buildDraftPayload` spreads `...current` and overwrites every field the
      // boxes can edit — but `htmlBody` has no box, so it was NEVER updated. An
      // edited draft therefore saved the edited plaintext alongside the HTML copy of
      // the PRE-edit wording, and `jmap/mutate.rs` writes both parts whenever
      // `html_body` is `Some`. An HTML reader (which is most mail clients) showed
      // text the sender had deleted: a silent divergence between what the user sent
      // and what the recipient read, on exactly the path — continuing a draft — that
      // is most likely to carry an HTML part at all.
      //
      // The chosen fix is INVALIDATE, not "stop carrying HTML into an editable
      // seed", and the reason is which half is the real defect. `htmlBody` is null
      // for every composer this app opens by itself (Compose, Reply, Forward, and
      // the agent's draft-ready), so a seed-level change would delete a
      // round-tripping capability that is sound in principle — the sanitizer runs at
      // ingest and an untouched HTML part still matches its text — while the
      // staleness would survive anyway, because `get_draft` returns `htmlBody` too,
      // so the store copy would still be carrying one. Invalidating at the one place
      // that knows whether the text moved fixes BOTH sources, and it is the narrower
      // claim: HTML is dropped precisely when it stops describing the body.
      //
      // The comparison is against the text the part arrived with, not against
      // `current.textBody`, because autosave rewrites the store copy with its own
      // payload — after the first autosave `current.textBody` IS the edited text and
      // would vouch for the stale part forever. A subject-only edit leaves the part
      // alone, which is correct: it still matches.
      htmlBody:
        htmlVouchRef.current !== null &&
        htmlVouchRef.current.text === body
          ? htmlVouchRef.current.html
          : null,
      attachmentBlobIds: attachments,
    };
  };

  // Debounced auto-save to JMAP Draft
  useEffect(() => {
    if (!composerDraft || !dirtyRef.current || !composerDraft.accountId) return;
    const timer = window.setTimeout(() => {
      const payload = buildDraftPayload();
      if (!payload) return;
      setSaveState("saving");
      void saveDraft(payload).then((saved) => {
        if (saved) {
          dirtyRef.current = false;
          setSaveState("saved");
        } else {
          setSaveState("idle");
        }
      });
    }, 1200);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [identityId, toText, ccText, bccText, subject, body, attachments]);

  if (!composerDraft) return null;

  const markDirty = () => {
    dirtyRef.current = true;
    setSaveState("idle");
  };

  const hasServerDraft = Boolean(composerDraft.draftId);

  // Two-step for the destructive button. `closeComposer` (the X) is the keep path;
  // this one deletes a real message from Fastmail, so the first press only arms it
  // and the copy changes to name what is about to happen.
  const handleDiscard = () => {
    if (hasServerDraft && !confirmDiscard) {
      setConfirmDiscard(true);
      return;
    }
    void discardDraft();
  };

  const handleSend = async () => {
    const payload = buildDraftPayload();
    if (!payload) return;
    const resolvedIdentityId = payload.identityId ?? identities[0]?.id ?? "";
    if (!resolvedIdentityId) return;

    setSending(true);
    try {
      let draftEmailId = payload.draftId;
      if (!draftEmailId || dirtyRef.current) {
        const saved = await saveDraft(payload);
        if (!saved) return;
        draftEmailId = saved.draftEmailId;
        dirtyRef.current = false;
      }
      const toSummary =
        payload.to.map((addr) => addr.email).join(", ") || "recipients";
      await queueSend({
        draftEmailId,
        identityId: resolvedIdentityId,
        subject: payload.subject || "(no subject)",
        toSummary,
      });
    } finally {
      setSending(false);
    }
  };

  const removeAttachment = (blobId: string) => {
    markDirty();
    setAttachments((prev) => prev.filter((id) => id !== blobId));
  };

  return (
    <section
      data-testid="mail-composer"
      aria-label="Email composer"
      className="m-1 mt-0 flex shrink-0 flex-col gap-2 rounded-xl border border-border bg-card p-3 shadow-sm"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="text-ui-sm font-semibold text-foreground">
          {composerDraft.inReplyTo ? "Reply" : "New Message"}
        </span>
        <div className="flex items-center gap-2">
          {saveState === "saving" ? (
            <MutedCaption>Saving draft…</MutedCaption>
          ) : saveState === "saved" ? (
            <MutedCaption>Draft saved</MutedCaption>
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Close composer"
            onClick={closeComposer}
          >
            <X className="size-3.5" />
          </Button>
        </div>
      </div>

      {draftAgentNotice ? (
        <div
          data-testid="mail-composer-agent-notice"
          className="flex items-center gap-1.5 rounded-md border border-border bg-surface px-2.5 py-1.5 text-ui-sm text-foreground"
        >
          <Sparkles className="size-3.5 shrink-0 text-brand" />
          <span>Draft prepared by agent — review before sending.</span>
        </div>
      ) : null}

      <div className="grid grid-cols-[56px_1fr] items-center gap-x-2 gap-y-1.5">
        {identities.length > 0 ? (
          <>
            <label
              htmlFor="mail-composer-from"
              className="text-ui-sm text-foreground-subtle"
            >
              From
            </label>
            <Select
              value={identityId || identities[0]?.id}
              onValueChange={(val) => {
                markDirty();
                setIdentityId(val);
              }}
            >
              <SelectTrigger id="mail-composer-from" className="w-full">
                <SelectValue placeholder="Select identity" />
              </SelectTrigger>
              <SelectContent>
                {identities.map((id) => (
                  <SelectItem key={id.id} value={id.id}>
                    {id.name ? `${id.name} <${id.email}>` : id.email}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </>
        ) : null}

        <label
          htmlFor="mail-composer-to"
          className="text-ui-sm text-foreground-subtle"
        >
          To
        </label>
        <div className="flex items-center gap-1.5">
          <Input
            id="mail-composer-to"
            placeholder="recipient@example.com"
            value={toText}
            onChange={(e) => {
              markDirty();
              setToText(e.target.value);
            }}
          />
          {!showCcBcc ? (
            <Button
              type="button"
              variant="ghost"
              size="xs"
              onClick={() => setShowCcBcc(true)}
            >
              Cc/Bcc
            </Button>
          ) : null}
        </div>

        {showCcBcc ? (
          <>
            <label
              htmlFor="mail-composer-cc"
              className="text-ui-sm text-foreground-subtle"
            >
              Cc
            </label>
            <Input
              id="mail-composer-cc"
              placeholder="cc@example.com"
              value={ccText}
              onChange={(e) => {
                markDirty();
                setCcText(e.target.value);
              }}
            />

            <label
              htmlFor="mail-composer-bcc"
              className="text-ui-sm text-foreground-subtle"
            >
              Bcc
            </label>
            <Input
              id="mail-composer-bcc"
              placeholder="bcc@example.com"
              value={bccText}
              onChange={(e) => {
                markDirty();
                setBccText(e.target.value);
              }}
            />
          </>
        ) : null}

        <label
          htmlFor="mail-composer-subject"
          className="text-ui-sm text-foreground-subtle"
        >
          Subject
        </label>
        <Input
          id="mail-composer-subject"
          placeholder="Subject"
          value={subject}
          onChange={(e) => {
            markDirty();
            setSubject(e.target.value);
          }}
        />
      </div>

      <Textarea
        id="mail-composer-body"
        aria-label="Message"
        rows={5}
        placeholder="Write your message…"
        value={body}
        onChange={(e) => {
          markDirty();
          setBody(e.target.value);
        }}
        className="min-h-24 resize-y"
      />

      {attachments.length > 0 ? (
        <div className="flex flex-wrap gap-1.5">
          {attachments.map((blobId) => (
            <span
              key={blobId}
              className="inline-flex items-center gap-1 rounded-md border border-border bg-surface px-2 py-0.5 text-ui-xs text-foreground-subtle"
            >
              <Paperclip className="size-3 shrink-0" />
              <span>{blobId}</span>
              <button
                type="button"
                aria-label={`Remove attachment ${blobId}`}
                onClick={() => removeAttachment(blobId)}
                className="text-foreground-subtle hover:text-foreground"
              >
                <X className="size-3" />
              </button>
            </span>
          ))}
        </div>
      ) : null}

      <div className="flex items-center justify-end gap-2">
        {/* Discard DELETES (the draft is on the server once autosave has run);
            the X above only closes and keeps it. The label says which, and with a
            saved draft behind it the first press asks before destroying. */}
        <Button
          type="button"
          variant="ghost"
          size="sm"
          data-testid="mail-composer-discard"
          onClick={handleDiscard}
        >
          {confirmDiscard
            ? "Delete draft?"
            : hasServerDraft
              ? "Discard draft"
              : "Discard"}
        </Button>
        <Button
          type="button"
          variant="default"
          size="sm"
          disabled={sending}
          onClick={() => void handleSend()}
          className="bg-primary text-primary-foreground"
        >
          <Send className="size-3.5" />
          Send
        </Button>
      </div>
    </section>
  );
}
