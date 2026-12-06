import { useState } from "react";
import {
  Bot,
  ChevronDown,
  ChevronRight,
  Languages,
  Loader2,
  PenLine,
  ShieldAlert,
  Sparkles,
  X,
} from "lucide-react";
import { useAppMode } from "../../store/appMode";
import { useMail } from "../../store/mail";
import { cacheKey, useMailAi } from "../../store/mailAi";
import { cn } from "../lib/utils";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui/select";

const TARGET_LANGUAGES = [
  "English",
  "Spanish",
  "French",
  "German",
  "Japanese",
  "Chinese",
  "Portuguese",
  "Italian",
  "Korean",
] as const;

export default function MailAiBar() {
  const activeThread = useMail((s) => s.activeThread);
  const mailSidecarOpen = useAppMode((s) => s.mailSidecarOpen);
  const toggleMailSidecar = useAppMode((s) => s.toggleMailSidecar);

  const summaryByThread = useMailAi((s) => s.summaryByThread);
  const translationByMessage = useMailAi((s) => s.translationByMessage);
  const phishingByMessage = useMailAi((s) => s.phishingByMessage);
  const aiLoading = useMailAi((s) => s.aiLoading);
  const aiError = useMailAi((s) => s.aiError);
  const runSummarize = useMailAi((s) => s.runSummarize);
  const runTranslate = useMailAi((s) => s.runTranslate);
  const runPhishingCheck = useMailAi((s) => s.runPhishingCheck);
  const runQuickDraft = useMailAi((s) => s.runQuickDraft);
  const escalateToMailSession = useMailAi((s) => s.escalateToMailSession);
  const clearSummary = useMailAi((s) => s.clearSummary);
  const clearTranslation = useMailAi((s) => s.clearTranslation);
  const clearPhishing = useMailAi((s) => s.clearPhishing);
  const clearError = useMailAi((s) => s.clearError);

  const [targetLang, setTargetLang] = useState<string>("English");
  const [summaryOpen, setSummaryOpen] = useState(true);
  const [translationOpen, setTranslationOpen] = useState(true);
  const [phishingOpen, setPhishingOpen] = useState(true);
  const [checkedItems, setCheckedItems] = useState<Record<string, boolean>>({});

  if (!activeThread) return null;

  const { summary: threadSummary, messages } = activeThread;
  const accountId = threadSummary.accountId;
  const threadId = threadSummary.id;
  const latestMessage =
    messages.length > 0 ? messages[messages.length - 1] : null;
  const latestMessageId = latestMessage?.id ?? null;

  // EVERY read below goes through `cacheKey(accountId, …)`. JMAP ids are short
  // opaque strings two accounts routinely mint for different objects, so a bare
  // `threadId` / `messageId` read here is how one account's summary, translation
  // or phishing verdict rendered on another account's message.
  const summaryResult = summaryByThread[cacheKey(accountId, threadId)];
  const translationResult = latestMessageId
    ? translationByMessage[cacheKey(accountId, latestMessageId)]
    : undefined;
  const phishingResult = latestMessageId
    ? phishingByMessage[cacheKey(accountId, latestMessageId)]
    : undefined;

  const summarizing = Boolean(
    aiLoading[cacheKey(accountId, `summarize:${threadId}`)],
  );
  const translating = Boolean(
    latestMessageId &&
      aiLoading[cacheKey(accountId, `translate:${latestMessageId}`)],
  );
  const checkingPhishing = Boolean(
    latestMessageId &&
      aiLoading[cacheKey(accountId, `phishing:${latestMessageId}`)],
  );
  const drafting = Boolean(
    aiLoading[cacheKey(accountId, `quickDraft:${threadId}`)],
  );

  const toggleActionItem = (key: string) => {
    setCheckedItems((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const handleEscalateSummary = () => {
    if (!summaryResult) return;
    const context = [
      `Continue helping with email thread "${threadSummary.subject || "(no subject)"}".`,
      `Summary: ${summaryResult.summary}`,
      summaryResult.actionItems.length > 0
        ? `Action items: ${summaryResult.actionItems.join("; ")}`
        : "",
    ]
      .filter(Boolean)
      .join("\n");
    void escalateToMailSession(accountId, threadId, context);
  };

  const riskBadgeClass = phishingResult
    ? cn(
        "rounded px-1.5 py-0.5 text-ui-xs font-medium uppercase",
        phishingResult.riskLevel === "high" &&
          "bg-destructive text-destructive-foreground",
        phishingResult.riskLevel === "medium" &&
          "bg-caution text-foreground-inverse",
        phishingResult.riskLevel === "low" &&
          "border border-border bg-surface text-foreground",
      )
    : "";

  return (
    <div
      data-testid="mail-ai-bar"
      className="flex shrink-0 flex-col border-b border-border bg-surface/50"
    >
      <div className="flex flex-wrap items-center gap-1.5 px-3 py-1.5">
        <Button
          type="button"
          variant="ghost"
          size="xs"
          disabled={summarizing}
          onClick={() => {
            setSummaryOpen(true);
            void runSummarize(accountId, threadId);
          }}
        >
          {summarizing ? (
            <Loader2 className="size-3 animate-spin" />
          ) : (
            <Sparkles className="size-3" />
          )}
          Summarize
        </Button>

        <div className="flex items-center gap-1">
          <Button
            type="button"
            variant="ghost"
            size="xs"
            disabled={!latestMessageId || translating}
            onClick={() => {
              if (!latestMessageId) return;
              setTranslationOpen(true);
              void runTranslate(accountId, latestMessageId, targetLang);
            }}
          >
            {translating ? (
              <Loader2 className="size-3 animate-spin" />
            ) : (
              <Languages className="size-3" />
            )}
            Translate
          </Button>
          <Select value={targetLang} onValueChange={setTargetLang}>
            <SelectTrigger
              variant="ghost"
              size="sm"
              aria-label="Target language"
              className="text-ui-xs"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent position="popper" align="start">
              {TARGET_LANGUAGES.map((lang) => (
                <SelectItem key={lang} value={lang}>
                  {lang}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <Button
          type="button"
          variant="ghost"
          size="xs"
          disabled={!latestMessageId || checkingPhishing}
          onClick={() => {
            if (!latestMessageId) return;
            setPhishingOpen(true);
            void runPhishingCheck(accountId, latestMessageId);
          }}
        >
          {checkingPhishing ? (
            <Loader2 className="size-3 animate-spin" />
          ) : (
            <ShieldAlert className="size-3" />
          )}
          Phishing Check
        </Button>

        <Button
          type="button"
          variant="ghost"
          size="xs"
          disabled={drafting}
          onClick={() => void runQuickDraft(accountId, threadId)}
        >
          {drafting ? (
            <Loader2 className="size-3 animate-spin" />
          ) : (
            <PenLine className="size-3" />
          )}
          Draft reply
        </Button>

        <Button
          type="button"
          variant="ghost"
          size="xs"
          aria-pressed={mailSidecarOpen}
          onClick={toggleMailSidecar}
          className={cn(
            "ml-auto",
            mailSidecarOpen && "bg-selected text-foreground",
          )}
        >
          <Bot className="size-3" />
          <span>Ask Agent</span>
          <MutedCaption>⌘J</MutedCaption>
        </Button>
      </div>

      {aiError ? (
        <div
          data-testid="mail-ai-error"
          className="flex items-center justify-between gap-2 border-t border-border bg-destructive/10 px-3 py-1.5 text-ui-sm text-destructive"
        >
          <span className="min-w-0 flex-1 truncate">{aiError}</span>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Dismiss AI error"
            onClick={clearError}
          >
            <X className="size-3" />
          </Button>
        </div>
      ) : null}

      {summaryResult || translationResult || phishingResult ? (
        <div className="flex flex-col gap-2 border-t border-border px-3 py-2">
          {summaryResult ? (
            <div
              data-testid="mail-ai-summary-card"
              className="rounded-lg border border-border bg-card p-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <button
                  type="button"
                  aria-label="Toggle summary"
                  aria-expanded={summaryOpen}
                  onClick={() => setSummaryOpen((prev) => !prev)}
                  className="flex items-center gap-1 text-ui-sm font-medium text-foreground"
                >
                  {summaryOpen ? (
                    <ChevronDown className="size-3.5 text-foreground-subtle" />
                  ) : (
                    <ChevronRight className="size-3.5 text-foreground-subtle" />
                  )}
                  <Sparkles className="size-3.5 text-brand" />
                  <span>Summary</span>
                </button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label="Dismiss summary"
                  onClick={() => clearSummary(accountId, threadId)}
                >
                  <X className="size-3" />
                </Button>
              </div>
              {summaryOpen ? (
                <div className="mt-2 flex flex-col gap-2 text-ui-sm text-foreground">
                  <p>{summaryResult.summary}</p>
                  {summaryResult.keyPoints.length > 0 ? (
                    <ul className="list-disc space-y-0.5 pl-4 text-foreground-subtle">
                      {summaryResult.keyPoints.map((point, idx) => (
                        <li key={idx}>{point}</li>
                      ))}
                    </ul>
                  ) : null}
                  {summaryResult.actionItems.length > 0 ? (
                    <div className="flex flex-col gap-1">
                      <MutedCaption>Action items</MutedCaption>
                      {summaryResult.actionItems.map((item, idx) => {
                        // Account-scoped for the same reason the caches are: the
                        // bar stays mounted across an account switch, so a bare
                        // `threadId` key would carry A's ticked checklist onto B's
                        // colliding thread id.
                        const key = cacheKey(accountId, `${threadId}:${idx}`);
                        const checked = Boolean(checkedItems[key]);
                        return (
                          <label
                            key={key}
                            className="flex items-center gap-2 text-ui-sm text-foreground"
                          >
                            <input
                              type="checkbox"
                              checked={checked}
                              onChange={() => toggleActionItem(key)}
                              className="size-3.5 rounded border-input-border"
                            />
                            <span
                              className={cn(
                                checked && "line-through text-foreground-subtle",
                              )}
                            >
                              {item}
                            </span>
                          </label>
                        );
                      })}
                    </div>
                  ) : null}
                  <div className="flex justify-end pt-1">
                    <Button
                      type="button"
                      variant="outline"
                      size="xs"
                      onClick={handleEscalateSummary}
                    >
                      Continue in Mail Session
                    </Button>
                  </div>
                </div>
              ) : null}
            </div>
          ) : null}

          {translationResult && latestMessageId ? (
            <div
              data-testid="mail-ai-translation-card"
              className="rounded-lg border border-border bg-card p-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <button
                  type="button"
                  aria-label="Toggle translation"
                  aria-expanded={translationOpen}
                  onClick={() => setTranslationOpen((prev) => !prev)}
                  className="flex items-center gap-1.5 text-ui-sm font-medium text-foreground"
                >
                  {translationOpen ? (
                    <ChevronDown className="size-3.5 text-foreground-subtle" />
                  ) : (
                    <ChevronRight className="size-3.5 text-foreground-subtle" />
                  )}
                  <Languages className="size-3.5 text-foreground-subtle" />
                  <span>Translated to {translationResult.targetLanguage}</span>
                  <span className="rounded border border-border bg-surface px-1.5 py-0.5 font-mono text-ui-xs text-foreground-subtle">
                    {translationResult.modelUsed}
                  </span>
                </button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label="Dismiss translation"
                  onClick={() => clearTranslation(accountId, latestMessageId)}
                >
                  <X className="size-3" />
                </Button>
              </div>
              {translationOpen ? (
                <p className="mt-2 whitespace-pre-wrap text-ui-sm text-foreground">
                  {translationResult.translatedText}
                </p>
              ) : null}
            </div>
          ) : null}

          {phishingResult && latestMessageId ? (
            <div
              data-testid="mail-ai-phishing-card"
              className="rounded-lg border border-border bg-card p-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <button
                  type="button"
                  aria-label="Toggle phishing check"
                  aria-expanded={phishingOpen}
                  onClick={() => setPhishingOpen((prev) => !prev)}
                  className="flex items-center gap-1.5 text-ui-sm font-medium text-foreground"
                >
                  {phishingOpen ? (
                    <ChevronDown className="size-3.5 text-foreground-subtle" />
                  ) : (
                    <ChevronRight className="size-3.5 text-foreground-subtle" />
                  )}
                  <ShieldAlert className="size-3.5 text-foreground-subtle" />
                  <span>Phishing Check</span>
                  <span
                    data-testid="phishing-risk-badge"
                    className={riskBadgeClass}
                  >
                    {phishingResult.riskLevel}
                  </span>
                </button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label="Dismiss phishing check"
                  onClick={() => clearPhishing(accountId, latestMessageId)}
                >
                  <X className="size-3" />
                </Button>
              </div>
              {phishingOpen ? (
                <div className="mt-2 flex flex-col gap-2 text-ui-sm text-foreground">
                  <p>{phishingResult.summary}</p>
                  <div className="flex flex-wrap gap-1.5">
                    <span className="rounded border border-border bg-surface px-1.5 py-0.5 text-ui-xs text-foreground-subtle">
                      SPF: {phishingResult.spf ?? "unknown"}
                    </span>
                    <span className="rounded border border-border bg-surface px-1.5 py-0.5 text-ui-xs text-foreground-subtle">
                      DKIM: {phishingResult.dkim ?? "unknown"}
                    </span>
                    <span className="rounded border border-border bg-surface px-1.5 py-0.5 text-ui-xs text-foreground-subtle">
                      DMARC: {phishingResult.dmarc ?? "unknown"}
                    </span>
                  </div>
                  {phishingResult.signals.length > 0 ? (
                    <ul className="list-disc space-y-0.5 pl-4 text-foreground-subtle">
                      {phishingResult.signals.map((signal, idx) => (
                        <li key={idx}>{signal}</li>
                      ))}
                    </ul>
                  ) : null}
                </div>
              ) : null}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
