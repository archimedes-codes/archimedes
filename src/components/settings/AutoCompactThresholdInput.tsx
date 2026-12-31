import { useEffect, useId, useState, type ReactElement } from "react";
import { Input } from "@/components/ui/input";

const VALIDATION_MESSAGE =
  "Enter a positive whole number of tokens, or leave blank for Automatic.";

/**
 * Draft-and-commit input for the optional auto-compaction token threshold.
 *
 * Blank is the Automatic state and commits `null`; any other value must be a
 * positive safe integer. Invalid drafts stay visible and are announced through
 * `role="alert"`, but never reach the settings save callback.
 */
export default function AutoCompactThresholdInput({
  value,
  onCommit,
  ariaLabel = "Auto-compact threshold tokens",
}: {
  value?: number | null;
  onCommit: (value: number | null) => void;
  ariaLabel?: string;
}): ReactElement {
  const [draft, setDraft] = useState(value == null ? "" : String(value));
  const [error, setError] = useState<string | null>(null);
  const errorId = useId();

  useEffect(() => {
    setDraft(value == null ? "" : String(value));
    setError(null);
  }, [value]);

  const commit = () => {
    const trimmed = draft.trim();
    if (trimmed === "") {
      setError(null);
      setDraft("");
      onCommit(null);
      return;
    }

    const parsed = Number(trimmed);
    if (
      !/^[0-9]+$/.test(trimmed) ||
      !Number.isSafeInteger(parsed) ||
      parsed <= 0 ||
      parsed > 0xffffffff
    ) {
      setError(VALIDATION_MESSAGE);
      return;
    }

    setError(null);
    setDraft(String(parsed));
    if (parsed !== value) onCommit(parsed);
  };

  return (
    <div className="w-48">
      <Input
        type="text"
        inputMode="numeric"
        pattern="[0-9]*"
        autoComplete="off"
        value={draft}
        placeholder="Automatic"
        aria-label={ariaLabel}
        aria-invalid={error !== null}
        aria-describedby={error !== null ? errorId : undefined}
        className="w-full text-right"
        onChange={(event) => {
          setDraft(event.currentTarget.value);
          setError(null);
        }}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.currentTarget.blur();
          } else if (event.key === "Escape") {
            event.preventDefault();
            setDraft(value == null ? "" : String(value));
            setError(null);
          }
        }}
      />
      {error !== null ? (
        <p
          id={errorId}
          role="alert"
          className="mt-1 text-ui-xs leading-4 text-destructive"
        >
          {error}
        </p>
      ) : null}
    </div>
  );
}
