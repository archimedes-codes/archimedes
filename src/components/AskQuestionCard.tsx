import { useEffect, useRef, useState } from "react";
import {
  CheckIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CircleHelpIcon,
  PencilLineIcon,
} from "lucide-react";
import {
  respondInteractiveRequest,
  type AskQuestionDto,
  type AskResponsePayload,
} from "../lib/tauri";
import { useInteractive } from "../store/interactive";
import type { InteractiveRequestData } from "../store/interactive";
import { useAsyncAction } from "../hooks/useAsyncAction";
import { useSessions } from "../store/sessions";
import { useSubagents } from "../store/subagents";
import { Button } from "./ui/button";
import { InlineMarkdown } from "./InlineMarkdown";
import { IpcErrorLine } from "./IpcErrorLine";
import { MutedCaption } from "./MutedCaption";
import { cn } from "./lib/utils";

/**
 * Per-question draft: selected preset option indexes, whether `Other` is
 * active, the inline `Other` free text, and a single per-question note
 * ("add more info"). Keeping one fixed note field per question instead of
 * mounting inputs beneath clicked options eliminates vertical layout shift.
 */
interface QuestionDraft {
  selected: number[];
  other: boolean;
  otherText: string;
  note: string;
}

const EMPTY_DRAFT: QuestionDraft = {
  selected: [],
  other: false,
  otherText: "",
  note: "",
};

/**
 * Normalize an option entry's label: live asks send `{ label }`, while legacy
 * recorded rows may replay bare strings (see `AskQuestionCard.keys.test.tsx`).
 */
function optionLabelOf(
  option: AskQuestionDto["options"][number] | string | undefined,
): string {
  if (typeof option === "string") return option;
  return option?.label ?? "";
}

/**
 * Stable draft key per question: prefers `question.id`, falling back to its
 * index so legacy recorded asks with missing `id`s never collide under
 * `undefined`.
 */
function questionKey(question: AskQuestionDto, index: number): string {
  return question.id || String(index);
}

/**
 * Build one question's wire result entry:
 * - Single preset selected + note → `"<label> - <note>"` (preserves the
 *   existing wire convention).
 * - Multiple presets selected (`multi`) + note → presets in `selectedOptions`,
 *   note carried in `customInput` (joined with `Other` text if both exist).
 * - `Other` only → `customInput` carries only the `Other` text (any stale
 *   preset note is ignored).
 */
function buildResult(
  question: AskQuestionDto,
  draft: QuestionDraft,
): { selectedOptions: string[]; customInput?: string } {
  const note = draft.note.trim();
  const otherText = draft.other ? draft.otherText.trim() : "";
  const labels = draft.selected.map((index) =>
    optionLabelOf(question.options[index]),
  );

  if (labels.length === 1) {
    const selectedOptions = [note ? `${labels[0]} - ${note}` : labels[0]!];
    return otherText ? { selectedOptions, customInput: otherText } : { selectedOptions };
  }

  if (labels.length > 1) {
    const customParts = [otherText, note].filter(Boolean);
    const customInput = customParts.join(" — ");
    return customInput
      ? { selectedOptions: labels, customInput }
      : { selectedOptions: labels };
  }

  if (!otherText) return { selectedOptions: [] };
  const customInput =
    question.multi && note ? `${otherText} — ${note}` : otherText;
  return { selectedOptions: [], customInput };
}

/** Whether the draft has an answer to submit (a selection or `Other` text). */
function draftHasAnswer(draft: QuestionDraft): boolean {
  return (
    draft.selected.length > 0 || (draft.other && draft.otherText.trim() !== "")
  );
}

/** Short single-line preview of a question's answer for step-pill tooltips. */
function answerPreviewOf(
  question: AskQuestionDto,
  draft: QuestionDraft,
): string {
  const parts = draft.selected.map((index) =>
    optionLabelOf(question.options[index]),
  );
  if (draft.other && draft.otherText.trim() !== "") {
    parts.push(draft.otherText.trim());
  }
  const joined = parts.join(", ");
  return joined.length > 64 ? `${joined.slice(0, 61)}…` : joined;
}

/**
 * The questions an `ask` request carries — ONE derivation shared by this card
 * and `MessageList`'s anchored row (issue #86 — see `isAskRowRenderable`).
 */
function askQuestionsOf(
  request: InteractiveRequestData | undefined,
): AskQuestionDto[] {
  return (request?.params as { questions?: AskQuestionDto[] } | undefined)
    ?.questions ?? [];
}

/**
 * Whether an `ask` request has anything to DRAW — the single rule behind both
 * the card (`if (!isAskRowRenderable(request)) return null`) and the anchored
 * transcript row in `MessageList`, which must not emit a padded `message-row`
 * for a card that would render `null`.
 */
export function isAskRowRenderable(
  request: InteractiveRequestData | undefined,
): boolean {
  return !!request && askQuestionsOf(request).length > 0;
}

/** Custom radio circle or rounded checkbox — replaces raw Unicode glyphs. */
function OptionIndicator({
  multi,
  selected,
  alignTop = true,
}: {
  multi: boolean;
  selected: boolean;
  alignTop?: boolean;
}) {
  if (multi) {
    return (
      <span
        aria-hidden
        className={cn(
          "flex size-4 shrink-0 items-center justify-center rounded-[4px] border transition-colors",
          alignTop && "mt-0.5",
          selected
            ? "border-interaction-ask-foreground bg-interaction-ask-foreground text-card"
            : "border-foreground-subtlest/70 bg-transparent",
        )}
      >
        {selected && <CheckIcon className="size-3 stroke-[2.75]" aria-hidden />}
      </span>
    );
  }
  return (
    <span
      aria-hidden
      className={cn(
        "flex size-4 shrink-0 items-center justify-center rounded-full border transition-colors",
        alignTop && "mt-0.5",
        selected
          ? "border-interaction-ask-foreground bg-interaction-ask-foreground/15"
          : "border-foreground-subtlest/70 bg-transparent",
      )}
    >
      {selected && (
        <span className="size-2 rounded-full bg-interaction-ask-foreground" />
      )}
    </span>
  );
}

/**
 * Inline card for an interactive `ask` request — quiet surface card with
 * clipped ask-tinted header, normal-ink prose with inline markdown, custom
 * radio/checkbox option rows, an inline zero-shift `Other` row, an always-
 * visible per-question note input (0px height jump on click), and stepped
 * navigation for multi-question asks.
 *
 * Correlation is keyed by `(source, toolCallId)` or `requestId`. "Who is
 * asking" comes from the resolved `agentName` in `useSubagents` (keyed by this
 * card's `sessionId`), never `request.source` (`"native"`).
 *
 * `autoFocus` (default `true`) lets lifted child gates opt out of taking focus
 * on mount so an incoming child question never steals the composer caret.
 */
export default function AskQuestionCard({
  sessionId,
  requestId,
  autoFocus = true,
}: {
  sessionId: string;
  requestId: string;
  autoFocus?: boolean;
}) {
  const request = useInteractive((state) =>
    (state.requests[sessionId] ?? []).find((r) => r.requestId === requestId),
  );
  const removeRequest = useInteractive((state) => state.removeRequest);
  const cardRef = useRef<HTMLDivElement>(null);
  const otherInputRef = useRef<HTMLInputElement>(null);
  const anchored = useSessions((state) => {
    if (!request || request.source !== "main" || !request.toolCallId) {
      return false;
    }
    const messages = state.messages[sessionId];
    if (!messages) return false;
    return messages.some(
      (m) => m.kind === "tool-call" && m.id === request.toolCallId,
    );
  });
  const isSubagent = request?.source.startsWith("subagent:") ?? false;
  const agentName = useSubagents(
    (state) => state.entries[sessionId]?.agentName,
  );
  const [queued, setQueued] = useState(
    () => !isSubagent && request?.toolCallId !== undefined,
  );
  const { busy, error, run } = useAsyncAction();
  const [drafts, setDrafts] = useState<Record<string, QuestionDraft>>({});
  const [stepIndex, setStepIndex] = useState(0);

  useEffect(() => {
    if (!queued) return;
    if (anchored) {
      setQueued(false);
      return;
    }
    const timer = setTimeout(() => setQueued(false), 1500);
    return () => clearTimeout(timer);
  }, [queued, anchored]);

  useEffect(() => {
    if (!queued && autoFocus) {
      if (!anchored) cardRef.current?.focus();
    }
  }, [queued, anchored, autoFocus]);

  const questions = askQuestionsOf(request);

  // Safety net: an empty-question ask still holds an open gate in the store
  // and blocks the worker, so auto-cancel and clear it once per instance.
  const cleared = useRef(false);
  const unrenderable = !!request && questions.length === 0;
  useEffect(() => {
    if (!unrenderable || cleared.current) return;
    cleared.current = true;
    void respondInteractiveRequest(sessionId, requestId, {
      cancelled: true,
      results: [],
    })
      .catch(() => {})
      .finally(() => removeRequest(sessionId, requestId));
  }, [unrenderable, sessionId, requestId, removeRequest]);

  if (!isAskRowRenderable(request)) return null;

  const draft = (key: string): QuestionDraft => drafts[key] ?? EMPTY_DRAFT;
  const updateDraft = (key: string, fn: (d: QuestionDraft) => QuestionDraft) =>
    setDrafts((prev) => ({ ...prev, [key]: fn(prev[key] ?? EMPTY_DRAFT) }));

  const toggleOption = (key: string, multi: boolean, index: number) =>
    updateDraft(key, (d) => {
      const selected = d.selected.includes(index)
        ? d.selected.filter((i) => i !== index)
        : multi
          ? [...d.selected, index]
          : [index];
      const other = multi ? d.other : false;
      return { ...d, selected, other };
    });

  const toggleOther = (key: string, multi: boolean) =>
    updateDraft(key, (d) => {
      const other = !d.other;
      const selected = multi ? d.selected : other ? [] : d.selected;
      return { ...d, other, selected };
    });

  const selectOther = (key: string, multi: boolean) =>
    updateDraft(key, (d) => ({
      ...d,
      other: true,
      selected: multi ? d.selected : [],
    }));

  const respond = (cancelled: boolean) => {
    const payload: AskResponsePayload = cancelled
      ? { cancelled: true, results: [] }
      : {
          cancelled: false,
          results: questions.map((q, index) => {
            const result = buildResult(q, draft(questionKey(q, index)));
            return result.customInput !== undefined
              ? {
                  id: q.id,
                  selectedOptions: result.selectedOptions,
                  customInput: result.customInput,
                }
              : { id: q.id, selectedOptions: result.selectedOptions };
          }),
        };
    return run(() =>
      respondInteractiveRequest(sessionId, requestId, payload).then(() =>
        removeRequest(sessionId, requestId),
      ),
    );
  };

  if (queued) {
    return (
      <div className="flex items-center gap-2 overflow-hidden rounded-xl border border-border bg-interaction-ask-surface px-3.5 py-2.5">
        <CircleHelpIcon
          className="size-3.5 shrink-0 text-interaction-ask-foreground"
          aria-hidden
        />
        <p className="text-ui-sm text-interaction-ask-foreground">
          {agentName ? `${agentName} is asking…` : "Agent is asking…"}
        </p>
      </div>
    );
  }

  const activeIndex = Math.min(stepIndex, questions.length - 1);
  const currentQuestion = questions[activeIndex]!;
  const currentKey = questionKey(currentQuestion, activeIndex);
  const currentDraft = draft(currentKey);
  const currentMulti = Boolean(currentQuestion.multi);
  const currentHasAnswer = draftHasAnswer(currentDraft);
  const isMultiQuestion = questions.length > 1;
  const isFirstStep = activeIndex === 0;
  const isLastStep = activeIndex === questions.length - 1;
  const canSubmit = questions.every((q, index) =>
    draftHasAnswer(draft(questionKey(q, index))),
  );
  const isOtherOnlySingle = !currentMulti && currentDraft.other;
  const noteDisabled = busy || isOtherOnlySingle;
  const enterActionHint =
    !isLastStep && !canSubmit ? "Enter next" : "Enter submit";

  return (
    <div
      ref={cardRef}
      tabIndex={-1}
      className="@container overflow-hidden rounded-xl border border-border bg-card focus-visible:outline focus-visible:outline-foreground-subtle/60"
      onKeyDown={(e) => {
        if (e.key === "Escape" && !busy) {
          e.preventDefault();
          // Stop propagation so ChatStream's global Esc handler does not also
          // cancel the in-flight parent turn.
          e.stopPropagation();
          void respond(true);
          return;
        }
        if (e.key !== "Enter" || busy) return;
        // Let footer & step-pill buttons keep their native Enter activation.
        if (
          e.target instanceof Element &&
          e.target.closest("[data-ask-nav]")
        ) {
          return;
        }
        if (canSubmit) {
          e.preventDefault();
          void respond(false);
        } else if (isMultiQuestion && !isLastStep && currentHasAnswer) {
          e.preventDefault();
          setStepIndex((i) => Math.min(questions.length - 1, i + 1));
        }
      }}
    >
      {/* Header strip: quiet ask tint + optional multi-question step pills. */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/70 bg-interaction-ask-surface px-3.5 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <CircleHelpIcon
            className="size-3.5 shrink-0 text-interaction-ask-foreground"
            aria-hidden
          />
          <span className="truncate text-ui-xs font-medium text-interaction-ask-foreground">
            {agentName || "Agent question"}
          </span>
          {currentMulti && (
            <span className="rounded-full border border-border/60 bg-card/70 px-1.5 py-0.5 text-ui-xs text-foreground-subtle">
              Multi-select
            </span>
          )}
        </div>

        {isMultiQuestion && (
          <div className="flex items-center gap-2">
            <nav aria-label="Questions" className="flex items-center gap-1">
              {questions.map((q, index) => {
                const qDraft = draft(questionKey(q, index));
                const answered = draftHasAnswer(qDraft);
                const active = index === activeIndex;
                const preview = answered ? answerPreviewOf(q, qDraft) : "";
                return (
                  <button
                    key={index}
                    type="button"
                    data-ask-nav="true"
                    disabled={busy}
                    aria-current={active ? "step" : undefined}
                    aria-label={`Question ${index + 1}${answered ? " (answered)" : ""}`}
                    title={
                      preview
                        ? `Question ${index + 1}: ${preview}`
                        : `Question ${index + 1} (unanswered)`
                    }
                    onClick={() => setStepIndex(index)}
                    className={cn(
                      "inline-flex h-5 min-w-6 items-center justify-center gap-1 rounded-full border px-1.5 text-ui-xs font-medium tabular-nums transition-colors disabled:opacity-50",
                      active
                        ? "border-interaction-ask-foreground/60 bg-card text-foreground shadow-2xs"
                        : answered
                          ? "border-transparent bg-interaction-ask-fill text-foreground hover:border-border-hover"
                          : "border-transparent text-foreground-subtle hover:bg-surface-hover hover:text-foreground",
                    )}
                  >
                    <span>{index + 1}</span>
                    {answered && (
                      <CheckIcon
                        className="size-2.5 text-interaction-ask-foreground"
                        aria-hidden
                      />
                    )}
                  </button>
                );
              })}
            </nav>
            <span className="text-ui-xs tabular-nums text-foreground-subtle">
              {activeIndex + 1} / {questions.length}
            </span>
          </div>
        )}
      </div>

      {/* Active question body (one step at a time). */}
      <div className="space-y-3 px-3.5 py-3">
        <div className="space-y-1.5">
          <p className="text-ui-base font-medium leading-relaxed [overflow-wrap:anywhere] text-foreground">
            <InlineMarkdown text={currentQuestion.question} />
          </p>
          {currentQuestion.description && (
            <p className="text-ui-sm leading-relaxed [overflow-wrap:anywhere] text-foreground-subtle">
              <InlineMarkdown
                text={currentQuestion.description}
                preserveLineBreaks
              />
            </p>
          )}
        </div>

        <div className="space-y-1.5">
          {currentQuestion.options.map((option, index) => {
            const label = optionLabelOf(option);
            const selected = currentDraft.selected.includes(index);
            const recommended = currentQuestion.recommended === index;
            return (
              // Position-keyed: labels may repeat within one question and
              // legacy rows may replay options as bare strings.
              <button
                key={index}
                type="button"
                aria-pressed={selected}
                disabled={busy}
                onClick={() => toggleOption(currentKey, currentMulti, index)}
                className={cn(
                  "flex w-full items-start gap-2.5 rounded-lg border px-3 py-2 text-left text-ui-base transition-colors disabled:opacity-50",
                  selected
                    ? "border-interaction-ask-foreground/50 bg-interaction-ask-fill"
                    : "border-border/60 bg-surface/40 hover:border-border-hover hover:bg-surface-hover",
                )}
              >
                <OptionIndicator multi={currentMulti} selected={selected} />
                <span className="min-w-0 flex-1 leading-snug [overflow-wrap:anywhere] text-foreground">
                  <InlineMarkdown text={label} />
                </span>
                {recommended && (
                  <span className="shrink-0 rounded-full bg-interaction-ask-surface px-2 py-0.5 text-ui-xs font-medium text-interaction-ask-foreground">
                    Recommended
                  </span>
                )}
              </button>
            );
          })}

          {/* Inline Other row — focusing or typing selects Other with 0px shift. */}
          <div
            className={cn(
              "flex w-full items-center gap-2.5 rounded-lg border px-3 py-2 transition-colors",
              currentDraft.other
                ? "border-interaction-ask-foreground/50 bg-interaction-ask-fill"
                : "border-border/60 bg-surface/40 hover:border-border-hover hover:bg-surface-hover",
              busy && "opacity-50",
            )}
          >
            <button
              type="button"
              disabled={busy}
              aria-label="Toggle Other option"
              aria-pressed={currentDraft.other}
              onClick={() => {
                const willEnable = !currentDraft.other;
                toggleOther(currentKey, currentMulti);
                if (willEnable) otherInputRef.current?.focus();
              }}
              className="flex shrink-0 items-center justify-center rounded-sm focus-visible:outline focus-visible:outline-foreground-subtle/60"
            >
              <OptionIndicator
                multi={currentMulti}
                selected={currentDraft.other}
                alignTop={false}
              />
            </button>
            <input
              ref={otherInputRef}
              type="text"
              disabled={busy}
              value={currentDraft.otherText}
              onFocus={() => {
                if (!currentDraft.other) {
                  selectOther(currentKey, currentMulti);
                }
              }}
              onChange={(e) => {
                const value = e.target.value;
                updateDraft(currentKey, (d) => ({
                  ...d,
                  other: true,
                  selected: currentMulti ? d.selected : [],
                  otherText: value,
                }));
              }}
              placeholder="Other (type your own)..."
              aria-label="Other (type your own)"
              className="min-w-0 flex-1 bg-transparent text-ui-base leading-snug text-foreground outline-none placeholder:text-foreground-subtle disabled:cursor-not-allowed"
            />
          </div>
        </div>

        {/* Fixed per-question note input — always mounted for 0px height jump. */}
        <div
          className={cn(
            "flex items-center gap-2 rounded-lg border border-input-border bg-input/60 px-2.5 py-1.5 transition-colors focus-within:border-input-border-focused",
            noteDisabled && "opacity-50",
          )}
        >
          <PencilLineIcon
            className="size-3.5 shrink-0 text-foreground-subtle"
            aria-hidden
          />
          <input
            type="text"
            disabled={noteDisabled}
            value={currentDraft.note}
            onChange={(e) =>
              updateDraft(currentKey, (d) => ({
                ...d,
                note: e.target.value,
              }))
            }
            placeholder={
              isOtherOnlySingle
                ? "Using custom answer above"
                : "Add more info (optional)..."
            }
            aria-label="Add more info (optional)"
            className="min-w-0 flex-1 bg-transparent text-ui-sm text-foreground outline-none placeholder:text-foreground-subtle disabled:cursor-not-allowed"
          />
        </div>
      </div>

      {/* Footer hints + navigation / actions. */}
      <div
        data-testid="ask-footer"
        className="flex flex-wrap items-center justify-between gap-2 border-t border-border/60 bg-surface/30 px-3.5 py-2.5"
      >
        <MutedCaption as="p" className="hidden @[360px]:block">
          {enterActionHint} · Esc cancel
        </MutedCaption>
        <div className="ml-auto flex items-center gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busy}
            data-ask-nav="true"
            onClick={() => void respond(true)}
          >
            Cancel
          </Button>
          {isMultiQuestion && !isFirstStep && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={busy}
              data-ask-nav="true"
              onClick={() => {
                const next = Math.max(0, activeIndex - 1);
                if (next === 0) cardRef.current?.focus({ preventScroll: true });
                setStepIndex(next);
              }}
            >
              <ChevronLeftIcon className="size-3.5" aria-hidden />
              Back
            </Button>
          )}
          {isMultiQuestion && !isLastStep && (
            <Button
              type="button"
              variant={canSubmit ? "outline" : "default"}
              size="sm"
              disabled={busy}
              data-ask-nav="true"
              onClick={() => {
                const next = Math.min(questions.length - 1, activeIndex + 1);
                if (next === questions.length - 1) {
                  cardRef.current?.focus({ preventScroll: true });
                }
                setStepIndex(next);
              }}
            >
              Next
              <ChevronRightIcon className="size-3.5" aria-hidden />
            </Button>
          )}
          {(!isMultiQuestion || isLastStep || canSubmit) && (
            <Button
              type="button"
              size="sm"
              disabled={busy || !canSubmit}
              data-ask-nav="true"
              onClick={() => void respond(false)}
            >
              Submit
            </Button>
          )}
        </div>
      </div>
      {error && <IpcErrorLine error={error} className="px-3 pb-2" />}
    </div>
  );
}
