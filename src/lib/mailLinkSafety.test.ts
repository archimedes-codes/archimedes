import { describe, expect, it } from "vitest";
import {
  extractLinksFromHtml,
  inspectEmailLink,
  rootDomainOf,
  tokenizePlainTextLinks,
} from "./mailLinkSafety";

describe("mailLinkSafety", () => {
  it("extracts root domains including multi-part public suffixes", () => {
    expect(rootDomainOf("actions.github.com")).toBe("github.com");
    expect(rootDomainOf("mail.bbc.co.uk")).toBe("bbc.co.uk");
    expect(rootDomainOf("192.168.1.1")).toBeNull();
  });

  it("matches sender root domain and splits URL host for bold highlighting", () => {
    const info = inspectEmailLink(
      "https://actions.github.com/org/repo/workflows?ref=main",
      "Manage workflow",
      "github.com",
    );
    expect(info.protocol).toBe("https");
    expect(info.host).toBe("actions.github.com");
    expect(info.display).toEqual({
      prefix: "https://",
      host: "actions.github.com",
      rest: "/org/repo/workflows?ref=main",
    });
    expect(info.matchesSender).toBe(true);
    expect(info.warnings).toEqual([]);
  });

  it("flags deceptive domain mismatch, punycode, raw IP, and unencrypted HTTP", () => {
    const spoofed = inspectEmailLink(
      "https://evil-login.example/steal",
      "https://paypal.com/verify",
      "paypal.com",
    );
    expect(spoofed.matchesSender).toBe(false);
    expect(spoofed.warnings.map((w) => w.kind)).toContain(
      "label_domain_mismatch",
    );

    const puny = inspectEmailLink(
      "https://xn--pypal-4ve.com/account",
      "Verify account",
      "paypal.com",
    );
    expect(puny.warnings.map((w) => w.kind)).toContain("punycode_domain");

    const ipHttp = inspectEmailLink(
      "http://203.0.113.10/login",
      "Sign in",
      "example.com",
    );
    expect(ipHttp.warnings.map((w) => w.kind)).toEqual(
      expect.arrayContaining(["unencrypted_http", "ip_address_host"]),
    );
  });

  it("does not false-positive mismatch warnings on filenames, versions, or email addresses", () => {
    const readme = inspectEmailLink(
      "https://github.com/org/repo/blob/main/README.md",
      "README.md",
      "github.com",
    );
    expect(readme.warnings).toEqual([]);

    const version = inspectEmailLink(
      "https://github.com/org/repo/releases/tag/v1.2",
      "Release v1.2",
      "github.com",
    );
    expect(version.warnings).toEqual([]);

    const emailLabel = inspectEmailLink(
      "https://github.com/settings",
      "Reply to alice@example.com",
      "github.com",
    );
    expect(emailLabel.warnings).toEqual([]);
  });

  it("extracts deduplicated links from HTML including image-button alt labels", () => {
    const html = `
      <p><a href="#top">Back to top</a></p>
      <p><a href="https://github.com/actions">Manage workflow</a></p>
      <p><a href="https://github.com/actions">Duplicate link</a></p>
      <p><a href="https://docs.github.com"><img alt="Docs banner" /></a></p>
    `;
    const links = extractLinksFromHtml(html, "github.com");
    expect(links.map((l) => [l.label, l.href])).toEqual([
      ["Manage workflow", "https://github.com/actions"],
      ["Docs banner", "https://docs.github.com"],
    ]);
  });

  it("tokenizes plain-text lines into text and clickable URL segments", () => {
    const segs = tokenizePlainTextLinks(
      "See https://github.com/org/repo/pull/42, or email mailto:help@github.com.",
    );
    expect(segs).toEqual([
      { text: "See ", href: null },
      {
        text: "https://github.com/org/repo/pull/42",
        href: "https://github.com/org/repo/pull/42",
      },
      { text: ", or email ", href: null },
      { text: "mailto:help@github.com", href: "mailto:help@github.com" },
      { text: ".", href: null },
    ]);
  });

  /**
   * FIX B (P2 SECURITY): full Mozilla Public Suffix List (ICANN + Private).
   *
   * Reducing hosts to their last two labels makes `a.github.io` and
   * `b.github.io` look like one organisation, and `bank.co.at` / `attacker.co.at`
   * or `foo.com.pl` / `bar.com.pl` likewise — turning "Matches sender" into a
   * badge a phisher can obtain on any shared hoster or unlisted ccTLD.
   */
  it("resolves registrable domains across multi-label ccTLDs and private hosting suffixes", () => {
    expect(rootDomainOf("bank.co.at")).toBe("bank.co.at");
    expect(rootDomainOf("attacker.co.at")).toBe("attacker.co.at");
    expect(rootDomainOf("foo.com.pl")).toBe("foo.com.pl");
    expect(rootDomainOf("bar.com.pl")).toBe("bar.com.pl");
    expect(rootDomainOf("a.github.io")).toBe("a.github.io");
    expect(rootDomainOf("b.github.io")).toBe("b.github.io");
    expect(rootDomainOf("sub.a.github.io")).toBe("a.github.io");
    expect(rootDomainOf("app.fly.dev")).toBe("app.fly.dev");
    expect(rootDomainOf("evil.pages.dev")).toBe("evil.pages.dev");
    expect(rootDomainOf("deploy.s3.amazonaws.com")).toBe(
      "deploy.s3.amazonaws.com",
    );
    // A host sitting directly ON a public suffix has no registrable owner.
    expect(rootDomainOf("github.io")).toBeNull();
    expect(rootDomainOf("co.at")).toBeNull();
  });

  it("does not call sibling tenants on shared hosting or multi-label ccTLDs a sender match", () => {
    const coTenant = inspectEmailLink(
      "https://b.github.io/deploy",
      "Deploy the app",
      "a.github.io",
    );
    expect(coTenant.matchesSender).toBe(false);
    expect(coTenant.warnings).toEqual([]);

    const coTenantCctld = inspectEmailLink(
      "https://attacker.co.at/verify",
      "Verify account",
      "bank.co.at",
    );
    expect(coTenantCctld.matchesSender).toBe(false);

    const coTenantPl = inspectEmailLink(
      "https://bar.com.pl/login",
      "Sign in",
      "foo.com.pl",
    );
    expect(coTenantPl.matchesSender).toBe(false);
  });

  it("flags label_domain_mismatch for deceptive links targeting shared hosting or bare suffixes", () => {
    const paypalToGithubPages = inspectEmailLink(
      "https://phisher.github.io/login",
      "https://paypal.com/signin",
      "paypal.com",
    );
    expect(paypalToGithubPages.matchesSender).toBe(false);
    expect(paypalToGithubPages.warnings.map((w) => w.kind)).toContain(
      "label_domain_mismatch",
    );

    const siblingGithubPages = inspectEmailLink(
      "https://evil.github.io/login",
      "https://alice.github.io/docs",
      "alice.github.io",
    );
    expect(siblingGithubPages.matchesSender).toBe(false);
    expect(siblingGithubPages.warnings.map((w) => w.kind)).toContain(
      "label_domain_mismatch",
    );

    // Even when the destination is a bare public suffix (`rootDomainOf === null`),
    // mismatch detection falls back to normalized host comparison instead of skipping.
    const paypalToBareSuffix = inspectEmailLink(
      "https://github.io/login",
      "https://paypal.com/signin",
      "paypal.com",
    );
    expect(paypalToBareSuffix.warnings.map((w) => w.kind)).toContain(
      "label_domain_mismatch",
    );
  });

  it("still matches a genuine sub-domain or the sender's own host", () => {
    expect(
      inspectEmailLink(
        "https://secure.example.org/pay",
        "Pay the invoice",
        "example.org",
      ).matchesSender,
    ).toBe(true);
    // The tenant's OWN host (and its subdomains) still match even under a shared suffix.
    expect(
      inspectEmailLink(
        "https://a.github.io/settings",
        "Open settings",
        "a.github.io",
      ).matchesSender,
    ).toBe(true);
    expect(
      inspectEmailLink(
        "https://docs.a.github.io/guide",
        "Read docs",
        "a.github.io",
      ).matchesSender,
    ).toBe(true);
  });
});
