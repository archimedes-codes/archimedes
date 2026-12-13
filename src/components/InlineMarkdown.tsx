import { Fragment, type ReactNode } from "react";

const INLINE_CODE_CLASS =
  "mx-0.5 rounded-md bg-markdown-inline-code/50 px-1.5 py-0.5 font-mono text-[0.875em] [overflow-wrap:anywhere]";

const ALNUM = /[A-Za-z0-9]/;

/**
 * Find the closing `**` for a bold span starting at `from`, skipping over
 * backtick code spans so `**use `a ** b` carefully**` closes on the outer `**`.
 */
function findClosingBold(text: string, from: number): number {
  let i = from;
  while (i < text.length - 1) {
    if (text[i] === "`") {
      const closeCode = text.indexOf("`", i + 1);
      if (closeCode > i + 1) {
        i = closeCode + 1;
        continue;
      }
    }
    if (
      text[i] === "*" &&
      text[i + 1] === "*" &&
      i > from &&
      !/\s/.test(text[i - 1]!)
    ) {
      return i;
    }
    i += 1;
  }
  return -1;
}

/**
 * Find the closing `*` for an italic span starting at `from`, skipping code
 * spans and refusing whitespace-adjacent or mid-word asterisks.
 */
function findClosingItalic(text: string, from: number): number {
  let i = from;
  while (i < text.length) {
    if (text[i] === "`") {
      const closeCode = text.indexOf("`", i + 1);
      if (closeCode > i + 1) {
        i = closeCode + 1;
        continue;
      }
    }
    if (
      text[i] === "*" &&
      text[i + 1] !== "*" &&
      text[i - 1] !== "*" &&
      i > from &&
      !/\s/.test(text[i - 1]!) &&
      (i + 1 === text.length || !ALNUM.test(text[i + 1]!))
    ) {
      return i;
    }
    i += 1;
  }
  return -1;
}

function parseInlineLine(text: string, keyPrefix: string): ReactNode[] {
  const nodes: ReactNode[] = [];
  let plain = "";
  let i = 0;
  let tokenIndex = 0;

  const flushPlain = () => {
    if (plain.length > 0) {
      nodes.push(plain);
      plain = "";
    }
  };

  while (i < text.length) {
    if (text[i] === "`") {
      const close = text.indexOf("`", i + 1);
      if (close > i + 1) {
        flushPlain();
        nodes.push(
          <code
            key={`${keyPrefix}:c${tokenIndex++}`}
            className={INLINE_CODE_CLASS}
          >
            {text.slice(i + 1, close)}
          </code>,
        );
        i = close + 1;
        continue;
      }
    }

    if (
      text[i] === "*" &&
      text[i + 1] === "*" &&
      i + 2 < text.length &&
      !/\s/.test(text[i + 2]!)
    ) {
      const close = findClosingBold(text, i + 2);
      if (close !== -1) {
        flushPlain();
        const k = `${keyPrefix}:b${tokenIndex++}`;
        nodes.push(
          <strong key={k} className="font-semibold">
            {parseInlineLine(text.slice(i + 2, close), k)}
          </strong>,
        );
        i = close + 2;
        continue;
      }
    }

    if (
      text[i] === "*" &&
      text[i + 1] !== "*" &&
      i + 1 < text.length &&
      !/\s/.test(text[i + 1]!) &&
      (i === 0 || !ALNUM.test(text[i - 1]!))
    ) {
      const close = findClosingItalic(text, i + 1);
      if (close !== -1) {
        flushPlain();
        const k = `${keyPrefix}:i${tokenIndex++}`;
        nodes.push(
          <em key={k}>{parseInlineLine(text.slice(i + 1, close), k)}</em>,
        );
        i = close + 1;
        continue;
      }
    }

    plain += text[i];
    i += 1;
  }

  flushPlain();
  return nodes;
}

/**
 * Lightweight phrasing-only inline markdown renderer for interactive prompts
 * (`AskQuestionCard` questions, descriptions, and option labels). Emits only
 * inline elements (`<code>`, `<strong>`, `<em>`, `<br>`), so it is valid
 * inside `<p>` and `<button>` without pulling in a full block markdown / Shiki
 * pipeline. Underscore italics are intentionally unsupported so `snake_case`
 * identifiers stay verbatim.
 */
export function InlineMarkdown({
  text,
  preserveLineBreaks = false,
}: {
  text: string;
  preserveLineBreaks?: boolean;
}) {
  if (!preserveLineBreaks) {
    return <>{parseInlineLine(text, "0")}</>;
  }
  const lines = text.split("\n");
  return (
    <>
      {lines.map((line, index) => (
        <Fragment key={index}>
          {index > 0 && <br />}
          {parseInlineLine(line, String(index))}
        </Fragment>
      ))}
    </>
  );
}
