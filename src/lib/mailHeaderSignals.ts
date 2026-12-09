import type { AuthHeaderResult, MailMessage } from "./tauri";

export type AuthSeverity = "pass" | "warn" | "neutral";

export interface AuthBadgeInfo {
  summary: string;
  severity: AuthSeverity;
  tooltip: string;
}

export interface HeaderMismatchSignal {
  id: string;
  severity: "warn" | "info";
  label: string;
  detail: string;
}

const FAIL_VERDICTS = new Set(["fail", "softfail", "permerror", "temperror"]);

function emailDomain(email: string | null | undefined): string | null {
  if (!email) return null;
  const trimmed = email.trim().toLowerCase();
  const at = trimmed.lastIndexOf("@");
  if (at <= 0 || at === trimmed.length - 1) return null;
  return trimmed.slice(at + 1);
}

/** True when `a` and `b` are the same domain or share a parent/subdomain relationship. */
function domainsAligned(a: string, b: string): boolean {
  const la = a.toLowerCase();
  const lb = b.toLowerCase();
  return la === lb || la.endsWith(`.${lb}`) || lb.endsWith(`.${la}`);
}

export function formatAuthSummary(auth: AuthHeaderResult): string {
  const parts: string[] = [];
  if (auth.spf) parts.push(`SPF: ${auth.spf}`);
  if (auth.dkim) parts.push(`DKIM: ${auth.dkim}`);
  if (auth.dmarc) parts.push(`DMARC: ${auth.dmarc}`);
  return parts.join(" · ") || auth.raw || "Authenticated";
}

export function authBadgeOf(auth: AuthHeaderResult | null): AuthBadgeInfo | null {
  if (!auth) return null;
  const summary = formatAuthSummary(auth);
  const verdicts = [auth.spf, auth.dkim, auth.dmarc]
    .filter((v): v is string => Boolean(v))
    .map((v) => v.trim().toLowerCase());

  let severity: AuthSeverity = "neutral";
  if (verdicts.some((v) => FAIL_VERDICTS.has(v))) {
    severity = "warn";
  } else if (auth.dmarc?.trim().toLowerCase() === "pass") {
    severity = "pass";
  }

  return {
    summary,
    severity,
    tooltip: auth.raw?.trim() ? auth.raw.trim() : summary,
  };
}

function extractAuthTagValue(raw: string, key: string): string | null {
  const escaped = key.replace(/\./g, "\\.");
  const re = new RegExp(`(?:^|[\\s;])${escaped}=([^\\s;>]+)`, "i");
  const match = raw.match(re);
  if (!match?.[1]) return null;
  return match[1].replace(/^["'<]+|["'>]+$/g, "").trim().toLowerCase() || null;
}

/**
 * Inspects a message's visible headers (`From`, `Reply-To`, `To`/`Cc`) and
 * `Authentication-Results` for mismatches:
 * - Display name masquerading as a different email address
 * - `Reply-To` pointing to a different address / domain than `From`
 * - `smtp.mailfrom` or DKIM `header.d` differing from the visible `From` domain
 * - Message `To`/`Cc` not including the active account's email (forwarded / Bcc)
 */
export function headerMismatchSignals(
  message: MailMessage,
  accountEmail?: string | null,
): HeaderMismatchSignal[] {
  const signals: HeaderMismatchSignal[] = [];
  const fromAddr = message.from[0];
  const fromEmail = fromAddr?.email?.trim().toLowerCase() ?? null;
  const fromDomain = emailDomain(fromEmail);

  // 1. Display name contains a different email address (classic spoofing pattern)
  const displayName = fromAddr?.name?.trim() ?? "";
  if (displayName && fromEmail) {
    const nameEmailMatch = displayName.match(/[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}/i);
    if (nameEmailMatch && nameEmailMatch[0].toLowerCase() !== fromEmail) {
      signals.push({
        id: "display-name-email",
        severity: "warn",
        label: "Display name differs from sender",
        detail: `Display name shows ${nameEmailMatch[0]}, but actual From address is ${fromEmail}`,
      });
    }
  }

  // 2. Reply-To differs from From
  const replyToEmail = message.replyTo[0]?.email?.trim().toLowerCase() ?? null;
  if (replyToEmail && fromEmail && replyToEmail !== fromEmail) {
    const replyDomain = emailDomain(replyToEmail);
    const sameDomain = Boolean(
      fromDomain && replyDomain && domainsAligned(fromDomain, replyDomain),
    );
    signals.push({
      id: "reply-to-mismatch",
      severity: sameDomain ? "info" : "warn",
      label: `Reply-To: ${replyToEmail}`,
      detail: `Replies go to ${replyToEmail} instead of ${fromEmail}`,
    });
  }

  // 3. Envelope / DKIM domain mismatch from Authentication-Results
  const rawAuth = message.authResults?.raw ?? "";
  const dmarcPassed = message.authResults?.dmarc?.trim().toLowerCase() === "pass";
  if (rawAuth && fromDomain) {
    const mailFrom = extractAuthTagValue(rawAuth, "smtp.mailfrom");
    const mailFromDomain = mailFrom ? (emailDomain(mailFrom) ?? mailFrom) : null;
    if (mailFromDomain && !domainsAligned(fromDomain, mailFromDomain)) {
      signals.push({
        id: "mailfrom-mismatch",
        severity: dmarcPassed ? "info" : "warn",
        label: `Sent via ${mailFromDomain}`,
        detail: `Envelope sender (smtp.mailfrom=${mailFrom}) differs from From domain (${fromDomain})`,
      });
    } else {
      const dkimDomain = extractAuthTagValue(rawAuth, "header.d");
      if (dkimDomain && !dmarcPassed && !domainsAligned(fromDomain, dkimDomain)) {
        signals.push({
          id: "dkim-domain-mismatch",
          severity: "warn",
          label: `Signed by ${dkimDomain}`,
          detail: `DKIM signature domain (header.d=${dkimDomain}) differs from From domain (${fromDomain})`,
        });
      }
    }
  }

  // 4. Addressed to someone else (forwarded / alias / Bcc)
  const normalizedAccount = accountEmail?.trim().toLowerCase() ?? null;
  if (normalizedAccount) {
    const recipients = [...message.to, ...message.cc]
      .map((a) => a.email.trim().toLowerCase())
      .filter(Boolean);
    if (
      recipients.length > 0 &&
      !recipients.includes(normalizedAccount) &&
      fromEmail !== normalizedAccount
    ) {
      signals.push({
        id: "forwarded-recipient",
        severity: "info",
        label: "Forwarded / Bcc",
        detail: `Addressed to ${recipients.join(", ")} rather than ${normalizedAccount}`,
      });
    }
  }

  return signals;
}
