import { getDomain } from "tldts";

export type EmailLinkWarningKind =
  | "label_domain_mismatch"
  | "punycode_domain"
  | "ip_address_host"
  | "unencrypted_http";

export interface EmailLinkWarning {
  kind: EmailLinkWarningKind;
  label: string;
  severity: "danger" | "caution";
}

export interface EmailLinkDisplayParts {
  /** Scheme + separator (e.g. `https://` or `mailto:`), or empty string. */
  prefix: string;
  /** Hostname (or mailto domain) to highlight prominently, or empty string. */
  host: string;
  /** Remaining port, path, query, and hash. */
  rest: string;
}

export interface InspectedEmailLink {
  href: string;
  label: string;
  protocol: "https" | "http" | "mailto" | "other";
  host: string | null;
  display: EmailLinkDisplayParts;
  /** `true` if destination shares root domain with sender, `false` if external, `null` if unknown. */
  matchesSender: boolean | null;
  warnings: EmailLinkWarning[];
}

export interface PlainTextSegment {
  text: string;
  href: string | null;
}

/** Common web TLDs used only to recognise bare domain claims inside visible link text. */
const COMMON_WEB_TLDS = new Set([
  "com",
  "org",
  "net",
  "io",
  "co",
  "gov",
  "edu",
  "app",
  "dev",
  "ai",
  "me",
  "info",
  "biz",
  "xyz",
  "uk",
  "de",
  "fr",
  "no",
  "se",
  "dk",
  "nl",
  "eu",
  "ca",
  "au",
  "nz",
  "jp",
  "ch",
  "es",
  "it",
  "pl",
  "casa",
  "cloud",
  "site",
  "online",
  "shop",
  "bank",
  "pay",
]);

function normalizeHost(raw: string): string {
  return raw.trim().toLowerCase().replace(/\.+$/, "");
}

/**
 * Registrable domain (eTLD+1) using the full Mozilla Public Suffix List (both
 * ICANN and Private sections via `tldts`).
 *
 * Including Private domains (`allowPrivateDomains: true`) treats shared-hosting
 * suffixes (`github.io`, `pages.dev`, `fly.dev`, `s3.amazonaws.com`, …) as
 * public suffixes so each tenant gets its own registrable domain (`a.github.io`
 * vs `b.github.io`, `bank.co.at` vs `attacker.co.at`, `foo.com.pl` vs
 * `bar.com.pl`) instead of collapsing unrelated tenants onto the landlord.
 * Returns `null` for IPs and bare public suffixes (e.g. `co.at`, `github.io`).
 */
export function rootDomainOf(host: string | null | undefined): string | null {
  if (!host) return null;
  const clean = normalizeHost(host);
  if (!clean || isIpHost(clean)) return null;
  return getDomain(clean, { allowPrivateDomains: true });
}

/**
 * Whether two hosts share the same registrable owner, for the "Matches sender" badge.
 */
function sameOwner(destHost: string, senderHost: string): boolean | null {
  const dest = normalizeHost(destHost);
  const sender = normalizeHost(senderHost);
  if (!dest || !sender) return null;
  if (dest === sender) return true;
  // A sub-domain of the sender's own host is that same owner however deep it sits.
  if (dest.endsWith(`.${sender}`)) return true;
  const destRoot = rootDomainOf(dest);
  const senderRoot = rootDomainOf(sender);
  if (!destRoot || !senderRoot) return null;
  return destRoot === senderRoot;
}

function isIpHost(host: string): boolean {
  const bare = host.replace(/^\[|\]$/g, "");
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(bare)) return true;
  if (bare.includes(":") && /^[0-9a-f:.]+$/i.test(bare)) return true;
  return false;
}

function parseUrlDisplay(href: string): {
  protocol: InspectedEmailLink["protocol"];
  host: string | null;
  display: EmailLinkDisplayParts;
} {
  const trimmed = href.trim();
  if (/^mailto:/i.test(trimmed)) {
    const restRaw = trimmed.slice(7);
    const addr = restRaw.split("?")[0] ?? "";
    const atIdx = addr.lastIndexOf("@");
    if (atIdx >= 0) {
      const host = normalizeHost(addr.slice(atIdx + 1));
      const localPlusAt = restRaw.slice(0, atIdx + 1);
      const afterHost = restRaw.slice(atIdx + 1 + (addr.length - atIdx - 1));
      return {
        protocol: "mailto",
        host: host || null,
        display: {
          prefix: `mailto:${localPlusAt}`,
          host,
          rest: afterHost,
        },
      };
    }
    return {
      protocol: "mailto",
      host: null,
      display: { prefix: "mailto:", host: "", rest: restRaw },
    };
  }

  try {
    const url = new URL(trimmed);
    const proto = url.protocol.toLowerCase();
    const protocol: InspectedEmailLink["protocol"] =
      proto === "https:" ? "https" : proto === "http:" ? "http" : "other";
    const host = normalizeHost(url.hostname);
    if (protocol === "https" || protocol === "http") {
      const auth =
        url.username || url.password
          ? `${url.username}${url.password ? `:${url.password}` : ""}@`
          : "";
      const port = url.port ? `:${url.port}` : "";
      const pathAndQuery = `${url.pathname === "/" && !url.search && !url.hash ? "" : url.pathname}${url.search}${url.hash}`;
      return {
        protocol,
        host: host || null,
        display: {
          prefix: `${protocol}://${auth}`,
          host,
          rest: `${port}${pathAndQuery}`,
        },
      };
    }
    return {
      protocol,
      host: host || null,
      display: { prefix: `${proto}//`, host, rest: trimmed.slice(`${proto}//${host}`.length) },
    };
  } catch {
    return {
      protocol: "other",
      host: null,
      display: { prefix: "", host: "", rest: trimmed },
    };
  }
}

/**
 * Extracts a claimed destination host when visible link text looks like a URL
 * or domain name (e.g. `https://github.com/org` or `paypal.com/signin`).
 * Avoids flagging normal filenames or version strings (`README.md`, `v1.2`).
 */
function claimedHostFromLabel(label: string): string | null {
  const trimmed = label.trim();
  if (!trimmed) return null;

  const explicitUrl = trimmed.match(/\bhttps?:\/\/([^\s/?#]+)/i);
  if (explicitUrl?.[1]) {
    try {
      return normalizeHost(new URL(`https://${explicitUrl[1]}`).hostname);
    } catch {
      return null;
    }
  }

  const bareDomain = trimmed.match(
    /(?:^|\s)((?:www\.)?[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+)(?:\/[^\s]*)?(?:\s|$)/i,
  );
  if (!bareDomain?.[1]) return null;
  const candidate = normalizeHost(bareDomain[1]);
  // Ignore email addresses in label text (e.g. "alice@example.com").
  const matchIdx = trimmed.toLowerCase().indexOf(candidate);
  if (matchIdx > 0 && trimmed[matchIdx - 1] === "@") {
    return null;
  }
  const parts = candidate.split(".");
  const tld = parts[parts.length - 1] ?? "";
  if (!COMMON_WEB_TLDS.has(tld) && !candidate.startsWith("www.")) {
    return null;
  }
  return candidate;
}

export function inspectEmailLink(
  href: string,
  label: string,
  senderDomain?: string | null,
): InspectedEmailLink {
  const trimmedHref = href.trim();
  const cleanLabel = label.replace(/\s+/g, " ").trim() || trimmedHref;
  const { protocol, host, display } = parseUrlDisplay(trimmedHref);

  const warnings: EmailLinkWarning[] = [];
  if (protocol === "http") {
    warnings.push({
      kind: "unencrypted_http",
      label: "Unencrypted HTTP",
      severity: "caution",
    });
  }
  if (host) {
    if (host.split(".").some((part) => part.startsWith("xn--"))) {
      warnings.push({
        kind: "punycode_domain",
        label: "Punycode domain",
        severity: "danger",
      });
    }
    if (isIpHost(host)) {
      warnings.push({
        kind: "ip_address_host",
        label: "IP address host",
        severity: "danger",
      });
    }
    const claimed = claimedHostFromLabel(cleanLabel);
    if (claimed) {
      const actualRoot = rootDomainOf(host);
      const claimedRoot = rootDomainOf(claimed);
      // Fail closed when either side has no registrable root (bare public
      // suffix, IP host, etc.) by comparing the normalized hosts directly.
      const mismatch =
        actualRoot && claimedRoot
          ? actualRoot !== claimedRoot
          : host !== claimed;
      if (mismatch) {
        warnings.push({
          kind: "label_domain_mismatch",
          label: `Text says ${claimed}`,
          severity: "danger",
        });
      }
    }
  }

  let matchesSender: boolean | null = null;
  if (host && senderDomain) {
    matchesSender = sameOwner(host, senderDomain);
  }

  return {
    href: trimmedHref,
    label: cleanLabel,
    protocol,
    host,
    display,
    matchesSender,
    warnings,
  };
}

/**
 * Extracts and deduplicates every clickable external/mailto link from sanitized
 * email HTML, preserving document order.
 */
export function extractLinksFromHtml(
  html: string,
  senderDomain?: string | null,
): InspectedEmailLink[] {
  if (!html || typeof DOMParser === "undefined") return [];
  const doc = new DOMParser().parseFromString(html, "text/html");
  const seen = new Set<string>();
  const out: InspectedEmailLink[] = [];

  for (const anchor of Array.from(doc.querySelectorAll("a[href]"))) {
    const rawHref = anchor.getAttribute("href")?.trim() ?? "";
    if (!rawHref || rawHref.startsWith("#")) continue;
    if (seen.has(rawHref)) continue;
    seen.add(rawHref);

    const imgAlt = anchor.querySelector("img")?.getAttribute("alt")?.trim() ?? "";
    const text =
      (anchor.textContent ?? "").replace(/\s+/g, " ").trim() ||
      imgAlt ||
      anchor.getAttribute("aria-label")?.trim() ||
      rawHref;
    out.push(inspectEmailLink(rawHref, text, senderDomain));
  }
  return out;
}

const PLAIN_TEXT_URL_RE = /\b(?:https?:\/\/|mailto:)[^\s<>"]+[^\s<>".,;:!?)\]}']/gi;

/**
 * Splits a plain-text email line into text and clickable URL segments while
 * stripping unmatched trailing punctuation cleanly.
 */
export function tokenizePlainTextLinks(line: string): PlainTextSegment[] {
  if (!line) return [{ text: "", href: null }];
  const segments: PlainTextSegment[] = [];
  let lastIndex = 0;

  for (const match of line.matchAll(PLAIN_TEXT_URL_RE)) {
    const raw = match[0];
    const start = match.index ?? 0;
    if (start > lastIndex) {
      segments.push({ text: line.slice(lastIndex, start), href: null });
    }
    segments.push({ text: raw, href: raw });
    lastIndex = start + raw.length;
  }

  if (lastIndex < line.length) {
    segments.push({ text: line.slice(lastIndex), href: null });
  }
  return segments.length > 0 ? segments : [{ text: line, href: null }];
}
