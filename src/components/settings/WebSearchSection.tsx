import { useEffect, useRef, useState } from "react";
import type { ReactElement } from "react";
import { EyeIcon, EyeOffIcon, PlayIcon } from "lucide-react";
import {
  externalOpen,
  getSearchProviderKeys,
  setSearchProviderKey,
  testSearchProvider,
  type AppSettings,
  type SearchProviderKeyDto,
  type WebSettings,
} from "@/lib/tauri";
import { describeIpcError } from "@/lib/ipcError";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  SettingsBadge,
  SettingsGroupCard,
  SettingsRow,
  closedSelectValue,
} from "./primitives";
import { TextField } from "./controls";
import { Input } from "@/components/ui/input";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";

export interface WebSearchSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
}

interface TestResultState {
  testing: boolean;
  result: { hits: number } | { error: string } | null;
}

/** Where each Search provider's API key is minted. Keys are the provider ids the crate
 *  knows (`SEARCH_PROVIDERS`) plus the desktop-owned ids, whose set lives in
 *  `commands/search_providers.rs`'s `DESKTOP_OWNED_SEARCH_PROVIDERS`; a key here
 *  with neither is dead code. `specstream` below belongs to the second population,
 *  and its own comment says why it can never join the first.
 *
 *  This table is the only frontend-local option, and it is local because there is
 *  no data source to read it from: `WebSettings` carries only the key fields,
 *  `defaultProvider` and `proxy` — no `keyUrl` — and `keyUrl` exists solely on
 *  `KnownProvider`/`ProviderConfig`, the MODEL catalog, which is a different
 *  vocabulary (an OpenAI-compatible model provider is not a Search provider). The
 *  crate's `SEARCH_PROVIDERS` and `AVAILABILITY_ORDER` are Rust constants no
 *  desktop table can join at runtime, so the ids here are a hand-copy — the same
 *  shape of copy `src-tauri/tests/search_provider_vocabulary.rs` exists to guard,
 *  though that pin reads the two provider LISTS and not this object.
 *
 *  `duckduckgo` is deliberately absent: it is keyless, its row already renders a
 *  `Keyless` badge, and a "Get key" link there would send a user to mint a
 *  credential that does not exist.
 *
 *  Every URL below is the page a person actually mints the key on (for SearXNG,
 *  which asks for a self-hosted instance and no key at all, the documentation
 *  home is the honest destination), and each was fetched and confirmed to answer
 *  200 — NOT 404 — when this was written. A vendor console host was avoided where
 *  a documentation host covers the same destination: those consoles sit behind
 *  Cloudflare and answer 403 to a non-browser client, which a human following the
 *  link in a real browser would never see, but which cannot be verified from here.
 *
 *  `as const satisfies Record<string, string>` rather than a `Record<string, string>`
 *  ANNOTATION, and the difference is the point: an annotation gives every lookup an
 *  index signature, so a deleted entry stays type-checked at the use site
 *  (`PROVIDER_KEY_URLS.tavily` on a table with no `tavily` key compiles) and the row
 *  silently loses its link. `as const` makes the keys exact, so removing an entry is
 *  a `tsc` error at the row that reads it — the only gate this table can have, since
 *  `src-tauri/tests/search_provider_vocabulary.rs` parses the two provider LISTS and
 *  not this object. */
const PROVIDER_KEY_URLS = {
  brave: "https://api-dashboard.search.brave.com/app/keys",
  tavily: "https://app.tavily.com/home",
  perplexity: "https://docs.perplexity.ai/docs/getting-started/quickstart",
  // The row collects an INSTANCE URL, not a key — this is where a person stands
  // one up (and where the JSON API they are pointing at is documented).
  searxng: "https://docs.searxng.org/",
  keenable: "https://docs.keenable.ai/api-keys",
  // The desktop-owned provider (ADR 0121) is NOT a crate `SEARCH_PROVIDERS` id, so it
  // joins neither the Default-provider select's closed option array nor its option menu —
  // `src-tauri/tests/search_provider_vocabulary.rs` `include_str!`s this file and parses
  // BOTH of those lists to compare them against the crate's constants, so putting this id
  // in either reddens a RUST test. It gets its own row and its own entry here.
  //
  // The destination is the site root and NOT a console deep link: keys are minted in
  // the workspace under **Agents & API**, and `https://specstream.ai/settings/api-keys`
  // answers 404 (measured) — a link that 404s strands the person further from the key
  // than the page they can navigate from. `https://specstream.ai/` answers 200.
  specstream: "https://specstream.ai/",
} as const satisfies Record<string, string>;

/** The ONE desktop-owned Search provider's storage key — the id
 *  `commands/search_providers.rs` writes and `agent/host_tools/exec/search.rs` reads.
 *  A hand-copy of a Rust `const` (the crate vocabulary is not nameable from TypeScript,
 *  the same reason `PROVIDER_KEY_URLS` above is a hand-copy) — and, unlike those,
 *  a hand-copy with NO PIN JOINING IT to the Rust side.
 *  `the_provider_id_spells_what_the_verb_reads` pins the VALUE of the Rust const
 *  (`crate::agent::host_tools::SPECSTREAM_PROVIDER_ID` — one const, consolidated so
 *  the verb and the Settings layer cannot drift to two spellings); it
 *  never reads this file, so it cannot see this literal. Nor does
 *  `src-tauri/tests/search_provider_vocabulary.rs`, which parses only the
 *  `closedSelectValue(…)` array and the `<SelectItem>` menu — and `specstream` is
 *  deliberately in neither, because it is not a crate `SEARCH_PROVIDERS` id.
 *  What a rename costs is therefore narrower than it looks, and the distinction IS
 *  the finding. The literal is NOT unobserved — `grep -c '"specstream"'` counts 18
 *  matching lines (one of them a comment) in `WebSearchSection.test.tsx` — the
 *  `providerId` of every `seed(…)` and the first argument of every
 *  `toHaveBeenCalledWith("specstream", …)` — 1 each
 *  in `SettingsPage.test.tsx` and `App.test.tsx`, and 5 in `tauri.test.ts`; re-run
 *  that grep rather than carrying these figures, which move with the tests. So
 *  renaming the literal reddens the TypeScript suite — the `rows.find(row =>
 *  row.providerId === …)` misses, the badge flips to `not configured` over a
 *  seeded-configured row, and the save assertions fail. What stays UNJOINABLE is the
 *  DRIFT those assertions cannot see: every one of them reads ONLY the TypeScript
 *  side, so no single test reads both this literal and the Rust const, and a rename
 *  on ONE side that the other does not follow is a mismatch nothing in the tree can
 *  observe. `commands/search_providers.rs`'s module header scopes the same claim from
 *  the other end, and it says this in its own words rather than mine: renaming the TS
 *  copy is LOUD on the TypeScript side and silent on the Rust side (no Rust test
 *  observes it), and the DRIFT is what nothing can observe from either. Keep the two
 *  documents in step — including the wording. Keep it byte-identical to
 *  the Rust const. */
const SPECSTREAM_PROVIDER_ID = "specstream";

function KeyedProviderRow({
  provider,
  label,
  description,
  apiKey,
  inputLabel,
  placeholder,
  keyUrl,
  settings,
  onCommit,
}: {
  provider: string;
  label: string;
  description: string;
  apiKey: string;
  inputLabel: string;
  placeholder: string;
  keyUrl: string;
  settings: AppSettings;
  onCommit: (val: string) => void;
}): ReactElement {
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<TestResultState["result"]>(null);
  const [showKey, setShowKey] = useState(false);

  const runTest = async () => {
    if (testing) return;
    setTesting(true);
    setResult(null);
    try {
      const hits = await testSearchProvider(provider, settings);
      setResult({ hits });
    } catch (e) {
      setResult({ error: describeIpcError(e) });
    } finally {
      setTesting(false);
    }
  };

  return (
    <SettingsRow
      label={label}
      description={description}
      controlLayout="wide"
      control={
        <div className="flex w-full items-center justify-end gap-2">
          {testing ? (
            <SettingsBadge>testing…</SettingsBadge>
          ) : result !== null ? (
            "hits" in result ? (
              <SettingsBadge>{`${result.hits} results`}</SettingsBadge>
            ) : (
              <SettingsBadge title={result.error}>error</SettingsBadge>
            )
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={`Test ${label}`}
            disabled={testing}
            onClick={() => void runTest()}
          >
            <PlayIcon className="size-3.5" />
          </Button>
          <div className="relative w-48 sm:w-64">
            <TextField
              type={showKey ? "text" : "password"}
              value={apiKey}
              placeholder={placeholder}
              ariaLabel={inputLabel}
              className="pr-8"
              onCommit={onCommit}
            />
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label={showKey ? "Hide API key" : "Show API key"}
              className="absolute top-1/2 right-1 -translate-y-1/2"
              onClick={() => setShowKey((v) => !v)}
            >
              {showKey ? (
                <EyeOffIcon className="size-3.5" />
              ) : (
                <EyeIcon className="size-3.5" />
              )}
            </Button>
          </div>
          {/* An External open (ADR 0051), NOT a `_blank` target: this app
              installs no `on_new_window` handler, so wry denies the new-window
              request and the link is a dead control. Same mechanism and same
              appearance as the model-provider row in `ProviderSection.tsx` —
              including passing no `cwd`, because these URLs are absolute. It is
              not `OpenAnchor`, which threads a `cwd` from `useSpaceCwd()` and
              would call `externalOpen(href, cwd)`; `SettingsPage.test.tsx` pins
              the one-argument form.

              Rendered UNCONDITIONALLY, and `keyUrl` is therefore required rather
              than optional: every call site passes a string out of
              `PROVIDER_KEY_URLS`, so the `: null` branch was dead code with no
              test — a row that could not render its link is not a state this
              section supports (the keyless provider, DuckDuckGo, is a different
              row that renders no link and no field at all). */}
          <a
            href={keyUrl}
            className="text-ui-base text-foreground-subtle hover:underline"
            onClick={(e) => {
              e.preventDefault();
              void externalOpen(keyUrl);
            }}
          >
            Get key
          </a>
        </div>
      }
    />
  );
}

function SearxngRow({
  settings,
  keyUrl,
  onCommit,
}: {
  settings: AppSettings;
  keyUrl: string;
  onCommit: (val: string) => void;
}): ReactElement {
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<TestResultState["result"]>(null);

  const runTest = async () => {
    if (testing) return;
    setTesting(true);
    setResult(null);
    try {
      const hits = await testSearchProvider("searxng", settings);
      setResult({ hits });
    } catch (e) {
      setResult({ error: describeIpcError(e) });
    } finally {
      setTesting(false);
    }
  };

  return (
    <SettingsRow
      label="SearXNG"
      description="Self-hosted SearXNG instance URL"
      controlLayout="wide"
      control={
        <div className="flex w-full items-center justify-end gap-2">
          {testing ? (
            <SettingsBadge>testing…</SettingsBadge>
          ) : result !== null ? (
            "hits" in result ? (
              <SettingsBadge>{`${result.hits} results`}</SettingsBadge>
            ) : (
              <SettingsBadge title={result.error}>error</SettingsBadge>
            )
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Test SearXNG"
            disabled={testing}
            onClick={() => void runTest()}
          >
            <PlayIcon className="size-3.5" />
          </Button>
          <TextField
            type="text"
            value={settings.web.searxngUrl}
            placeholder="http://localhost:8080"
            ariaLabel="SearXNG URL"
            className="w-48 sm:w-64"
            onCommit={onCommit}
          />
          {/* Same link, same mechanism as `KeyedProviderRow` above (see the
              comment there for why this is an External open and not `_blank`).
              The label is "Get key" in all SIX rows that carry a link — the five
              crate rows and the SpecStream row below — and this row is the one
              place that label is strictly inaccurate: SearXNG asks for a
              SELF-HOSTED INSTANCE URL, not a key, so there is no key to get and
              the destination is the SearXNG documentation home. It is kept
              anyway, on the deliberate judgement that one uniform action label
              across six rows beats one row's link reading differently for a
              person scanning the column, and the row's own description ("Self-
              hosted SearXNG instance URL") states what the field really takes.

              `keyUrl` is REQUIRED here for the same reason it is required on
              `KeyedProviderRow`, and this row used to be the exception that
              contradicted the comment next door: it declared `keyUrl?: string`
              and rendered `{keyUrl ? … : null}` while its SINGLE call site
              passes `PROVIDER_KEY_URLS.searxng`, a string. That `: null` branch
              was dead code with no test, one function below the comment
              declaring such a branch dead. */}
          <a
            href={keyUrl}
            className="text-ui-base text-foreground-subtle hover:underline"
            onClick={(e) => {
              e.preventDefault();
              void externalOpen(keyUrl);
            }}
          >
            Get key
          </a>
        </div>
      }
    />
  );
}

/**
 * The desktop-owned Search provider's key row (ADR 0121) — deliberately unlike the six
 * rows above it, in the three ways that are load-bearing.
 *
 * **Its state is QUERIED, not passed down.** The six crate rows read
 * `settings.web.<provider>ApiKey` out of the settings document the page owns. This key
 * CANNOT be in that document — `WebSettings` is the crate's type and a new field on it
 * is the crate release ADR 0121 exists to avoid — so the value lives in
 * `search_provider_keys` and the row asks for its own state. The consequence is that the
 * badge is rendered from what the DATABASE answers (on mount, and again after every
 * save), so it says what is stored rather than what was last typed, and it survives a
 * reload without a `useState` to survive it for.
 *
 * **It is write-only.** `get_search_provider_keys` answers `configured` /
 * `hasEnvOverride` and NO key, so the field is never pre-filled and its placeholder is
 * the state sentence. The keyed rows above echo a stored key into a `password` input and
 * hand the person an eye icon to reveal it; that pattern is not extended here, because an
 * IPC response carrying a credential is loggable, frame-serialisable and cacheable by
 * whoever calls next.
 *
 * It is NOT a fifth `KeyedProviderRow`: `testSearchProvider("specstream", …)` would be
 * refused by the Rust `test_search_provider` (`Unknown search provider` — the id is not
 * in the crate's `SEARCH_PROVIDERS`), and the row owns no Test button for that reason.
 *
 * The fetch is SECTION-level, exactly as `SettingsPage.tsx` does for `getProviderBudget`,
 * whose comment names the trap: `src/App.test.tsx` mocks the barrel by spreading
 * `vi.importActual`, so a boot fetch it does not mock reaches the real wrapper, rejects
 * outside a webview, and reddens tests that never mention it.
 *
 * **A read it cannot get is not an answer.** The badge has THREE states, not two:
 * `configured`, `not configured`, and `…` for "the read is in flight, or it failed".
 * The third exists because Save's empty draft is not a no-op — `""` IS the clear — so a
 * row that mistook "cannot look" for "no key" would offer a control that deletes a
 * stored credential under a label that reads as "check, then save". Save is disabled
 * while the status is unknown; the field stays editable, and what the guard refuses
 * is the destructive click — nothing else. It does NOT cost the row its
 * recoverability: `unknown` has exactly ONE way out, a `Retry` control that re-runs
 * the read and is deliberately NOT gated on `unknown`. That gate is the point. Save
 * is the only other control that re-reads (its `finally` calls `readStatus`) and
 * Save IS gated on `unknown`, so before Retry existed the failed read disabled both
 * the claim and the only route back, and a transient `get_search_provider_keys`
 * rejection stranded the row on `…` until the person left Settings and came back.
 */
function SpecStreamRow(): ReactElement {
  // `undefined` and `null` are DIFFERENT answers and the row must not merge them.
  //  • `undefined` — no answer yet: the mount read is in flight, or it FAILED. The
  //    row knows nothing and must claim nothing: badge `…`, Save disabled.
  //  • `null` — the database answered, and what it answered is that no row exists.
  //    That genuinely IS `not configured`, and Save stays available.
  // Merging the two (the shape this row shipped with: `setStatus(null)` in the
  // `.catch`) is not a cosmetic conflation. `save()` sends the draft verbatim and
  // `""` IS the clear — storage trims and takes the DELETE branch — so a transient
  // read failure used to render "not configured" over a key that WAS stored, leave
  // Save enabled with an empty draft, and destroy a credential the person cannot
  // re-create without minting a new one at the vendor.
  const [status, setStatus] = useState<SearchProviderKeyDto | null | undefined>(
    undefined,
  );
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  // The request sequence. `readStatus` is called on mount AND after every save, and
  // its answers are separate promises with NO ordering between them: without a
  // guard, a request issued earlier can settle AFTER one issued later and repaint
  // the badge with the state that was true before the write. Each call stamps its
  // own number and its settlement is applied only while it is still the newest
  // stamp. The racing pair in practice is two post-save re-reads — a second save
  // can land while the first save's read is still in flight, because `save()`'s
  // `finally` fires the re-read without awaiting it (the row must not hold the
  // `saving` badge open for a second round trip). The mount read is the third
  // caller, and it is now structurally unable to be the late one over a SAVE: Save
  // is disabled while the status is unknown, so no click can happen before it.
  const requestId = useRef(0);

  const readStatus = () => {
    const id = ++requestId.current;
    const apply = (next: SearchProviderKeyDto | null | undefined) => {
      // A superseded answer is DROPPED, never applied — including its rejection,
      // which would otherwise stamp `undefined` over a newer real answer.
      if (id === requestId.current) setStatus(next);
    };
    getSearchProviderKeys()
      .then((rows) =>
        apply(rows.find((row) => row.providerId === SPECSTREAM_PROVIDER_ID) ?? null),
      )
      // A failed read is NOT a "no key" answer, so it degrades to `undefined` (the
      // claim-free state) and not to `null` (the real empty answer). The row shows
      // `…` and refuses to write, because the only thing it could write from here
      // is a clear it has no evidence for.
      .catch(() => apply(undefined));
  };

  useEffect(() => {
    readStatus();
    // MOUNT ONLY, and the empty array is correct rather than an oversight to silence:
    // `readStatus` closes over nothing that changes between renders, so naming it as a
    // dependency would re-fetch on every render. The repo runs no eslint (AGENTS.md —
    // `pnpm build`'s `tsc` is the frontend's only gate), so there is no rule to disable
    // here; the sentence is the annotation.
  }, []);

  const save = async () => {
    if (saving) return;
    setSaving(true);
    setSaved(false);
    setSaveError(null);
    try {
      // The draft goes out VERBATIM, including the empty string — `""` IS the clear
      // (storage trims, and an empty result deletes the row), so the row must not
      // short-circuit it or the badge would show `configured` over a key the person
      // just tried to remove.
      const sent = draft;
      await setSearchProviderKey(SPECSTREAM_PROVIDER_ID, sent);
      // The clear is for the value THAT WRITE saved, and the field may not hold that
      // value any more: the input stays editable while the write is in flight, so a
      // keystroke that lands inside the window is newer than the value on the wire,
      // and an unconditional `setDraft("")` would delete work the app never stored.
      // The field cannot be disabled for the duration instead — disabling it mid-write
      // is a control that changes state under a person who is typing — and the
      // functional form is what makes the comparison race-free: it reads the draft as
      // of the commit, not as of the moment `save()` closed over it.
      //
      // This costs the row nothing it was relying on. The ordinary save (draft
      // untouched between click and success) still clears, because then the draft IS
      // the value that was sent — and clearing is load-bearing here, not tidiness: the
      // read is write-only by design, so a field left holding the saved key would put
      // back into the DOM the secret the wire was built never to return.
      setDraft((current) => (current === sent ? "" : current));
      setSaved(true);
    } catch (e) {
      setSaveError(describeIpcError(e));
    } finally {
      setSaving(false);
      // Re-read rather than assume: the badge is the database's answer, and the whole
      // point of a queried status is that the row does not remember its own write.
      readStatus();
    }
  };

  // `status === undefined` is the unknown state (in flight or failed) — see the
  // state declaration. Both derived values read it explicitly rather than leaning
  // on `??`, because the whole point is that unknown is not false.
  const unknown = status === undefined;
  const configured = status?.configured ?? false;
  const hasEnvOverride = status?.hasEnvOverride ?? false;

  return (
    <SettingsRow
      label="SpecStream"
      description={
        <>
          API key for the <code>specstream_search</code> tool — stored on this machine,
          not in the settings file
          {hasEnvOverride
            ? ". SPECSTREAM_API_KEY is set and takes precedence over the key stored here."
            : "."}
        </>
      }
      controlLayout="wide"
      control={
        <div className="flex w-full items-center justify-end gap-2">
          {saving ? (
            <SettingsBadge>saving…</SettingsBadge>
          ) : saveError !== null ? (
            <SettingsBadge title={saveError}>error</SettingsBadge>
          ) : saved ? (
            <SettingsBadge>saved</SettingsBadge>
          ) : null}
          {/* THREE states, and the third is the one that prevents the data loss:
              `…` while the status is unknown (in flight or the read failed) rather
              than a claim about a key the row has not been able to look up. */}
          <SettingsBadge>
            {unknown ? "…" : configured ? "configured" : "not configured"}
          </SettingsBadge>
          {/* The ONE way out of `unknown`, and it exists because Save cannot be it.
              `readStatus` has two callers — the mount effect and `save()`'s
              `finally` — and the control that fires the second is disabled by the
              very state the failure produced, so a transient read failure used to
              strand the row on `…` until the person left Settings and came back.
              Retry re-runs the read, and it is deliberately NOT gated on
              `unknown`: a control disabled by the state it exists to escape is the
              defect wearing a different label. `saving` needs no term here — Save
              is disabled while `unknown`, so no write can be in flight in the only
              branch that renders this.

              `variant="ghost"` + `size="xs"` is the repo's small-text-button idiom
              (`TaskDescription.tsx`'s `Edit`, `NodeSettingsBody.tsx`'s `Cancel`) —
              no new style, and NOT `SettingsBadge`, which is a `<span>` and cannot
              be clicked. The visible text is the accessible name, and the
              `aria-label` keeps the row's naming family (`Save SpecStream key`)
              while still containing that visible text. */}
          {unknown ? (
            <Button
              type="button"
              variant="ghost"
              size="xs"
              aria-label="Retry SpecStream key status read"
              onClick={() => readStatus()}
            >
              Retry
            </Button>
          ) : null}
          {/* A live `Input`, NOT a `TextField`: the Save button's click is what commits
              the draft, and a blur-only draft would still hold the empty string when the
              click lands (jsdom fires no blur on a click) — the
              `ProviderAuthSection.tsx` paste-token row states the same rule. */}
          <Input
            type="password"
            // NEVER the stored key: the read has no key field to supply one from, and
            // this value is the draft the person is typing, nothing more.
            value={draft}
            placeholder="Not configured"
            aria-label="SpecStream API key"
            className="w-48 sm:w-64"
            onChange={(event) => setDraft(event.currentTarget.value)}
          />
          <Button
            type="button"
            size="sm"
            // `unknown` is in the guard, and it is the load-bearing term: an empty
            // draft is not a no-op, it is the CLEAR (storage trims and deletes), so
            // Save must not be clickable while the row does not know whether a key
            // is stored. `saving` alone was the bug.
            disabled={saving || unknown}
            aria-label="Save SpecStream key"
            onClick={() => void save()}
          >
            Save
          </Button>
          {/* Same mechanism as the five crate rows (see `KeyedProviderRow`): an External
              open, one argument, never `target="_blank"` and never `OpenAnchor` —
              `SettingsPage.test.tsx` pins the arity. */}
          <a
            href={PROVIDER_KEY_URLS.specstream}
            className="text-ui-base text-foreground-subtle hover:underline"
            onClick={(e) => {
              e.preventDefault();
              void externalOpen(PROVIDER_KEY_URLS.specstream);
            }}
          >
            Get key
          </a>
        </div>
      }
    />
  );
}

function DuckDuckGoRow({ settings }: { settings: AppSettings }): ReactElement {
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<TestResultState["result"]>(null);

  const runTest = async () => {
    if (testing) return;
    setTesting(true);
    setResult(null);
    try {
      const hits = await testSearchProvider("duckduckgo", settings);
      setResult({ hits });
    } catch (e) {
      setResult({ error: describeIpcError(e) });
    } finally {
      setTesting(false);
    }
  };

  return (
    <SettingsRow
      label="DuckDuckGo"
      description="Keyless · always available"
      controlLayout="wide"
      control={
        <div className="flex w-full items-center justify-end gap-2">
          {testing ? (
            <SettingsBadge>testing…</SettingsBadge>
          ) : result !== null ? (
            "hits" in result ? (
              <SettingsBadge>{`${result.hits} results`}</SettingsBadge>
            ) : (
              <SettingsBadge title={result.error}>error</SettingsBadge>
            )
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Test DuckDuckGo"
            disabled={testing}
            onClick={() => void runTest()}
          >
            <PlayIcon className="size-3.5" />
          </Button>
          <SettingsBadge>Keyless</SettingsBadge>
        </div>
      }
    />
  );
}

export default function WebSearchSection({
  settings,
  onSave,
}: WebSearchSectionProps): ReactElement | null {
  if (settings === null) return null;

  const updateField = <K extends keyof WebSettings>(field: K, value: WebSettings[K]) => {
    onSave({
      web: {
        ...settings.web,
        [field]: value,
      },
    });
  };

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS["web-search"].title}
        subtitle={SECTION_HEADERS["web-search"].subtitle}
      />

      <SettingsSectionGroup
        title="Search providers"
        description="Configure Search providers and proxy for web_search and fetch_content tools."
      >
        <SettingsGroupCard>
          <KeyedProviderRow
            provider="brave"
            label="Brave Search"
            description="API key for Brave Search API"
            apiKey={settings.web.braveApiKey}
            inputLabel="Brave API key"
            placeholder="Brave API key"
            keyUrl={PROVIDER_KEY_URLS.brave}
            settings={settings}
            onCommit={(val) => updateField("braveApiKey", val)}
          />

          <KeyedProviderRow
            provider="tavily"
            label="Tavily"
            description="API key for Tavily Search API"
            apiKey={settings.web.tavilyApiKey}
            inputLabel="Tavily API key"
            placeholder="Tavily API key"
            keyUrl={PROVIDER_KEY_URLS.tavily}
            settings={settings}
            onCommit={(val) => updateField("tavilyApiKey", val)}
          />

          <KeyedProviderRow
            provider="perplexity"
            label="Perplexity"
            description="API key for Perplexity Sonar API"
            apiKey={settings.web.perplexityApiKey}
            inputLabel="Perplexity API key"
            placeholder="Perplexity API key"
            keyUrl={PROVIDER_KEY_URLS.perplexity}
            settings={settings}
            onCommit={(val) => updateField("perplexityApiKey", val)}
          />

          <SearxngRow
            keyUrl={PROVIDER_KEY_URLS.searxng}
            settings={settings}
            onCommit={(val) => updateField("searxngUrl", val)}
          />

          <KeyedProviderRow
            provider="keenable"
            label="Keenable"
            description="API key for Keenable Search API — Keenable logs queries with no fixed retention and may use them to train models."
            apiKey={settings.web.keenableApiKey}
            inputLabel="Keenable API key"
            placeholder="Keenable API key"
            keyUrl={PROVIDER_KEY_URLS.keenable}
            settings={settings}
            onCommit={(val) => updateField("keenableApiKey", val)}
          />

          <DuckDuckGoRow settings={settings} />

          <SpecStreamRow />
        </SettingsGroupCard>
      </SettingsSectionGroup>

      <SettingsSectionGroup title="Routing & proxy">
        <SettingsGroupCard>
          <SettingsRow
            label="Default provider"
            description="Primary Search provider to query before fallback"
            settingId="web-search.defaultProvider"
            controlLayout="wide"
            control={
              <div className="flex w-full items-center justify-end">
                <Select
                  value={closedSelectValue(
                    settings.web.defaultProvider,
                    ["auto", "brave", "tavily", "perplexity", "searxng", "keenable", "duckduckgo"],
                    "auto",
                  )}
                  onValueChange={(val) => updateField("defaultProvider", val)}
                >
                  <SelectTrigger aria-label="Default provider" className="w-48 sm:w-64">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="auto">Auto (fallback order)</SelectItem>
                    <SelectItem value="brave">
                      Brave Search{!settings.web.braveApiKey && " (not configured)"}
                    </SelectItem>
                    <SelectItem value="tavily">
                      Tavily{!settings.web.tavilyApiKey && " (not configured)"}
                    </SelectItem>
                    <SelectItem value="perplexity">
                      Perplexity{!settings.web.perplexityApiKey && " (not configured)"}
                    </SelectItem>
                    <SelectItem value="searxng">
                      SearXNG{!settings.web.searxngUrl && " (not configured)"}
                    </SelectItem>
                    <SelectItem value="keenable">
                      Keenable{!settings.web.keenableApiKey && " (not configured)"}
                    </SelectItem>
                    <SelectItem value="duckduckgo">DuckDuckGo</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            }
          />

          <SettingsRow
            label="Proxy"
            description="HTTP or HTTPS proxy URL for web requests (empty = HTTPS_PROXY / HTTP_PROXY env)"
            settingId="web-search.proxy"
            controlLayout="wide"
            control={
              <div className="flex w-full items-center justify-end">
                <TextField
                  type="text"
                  value={settings.web.proxy}
                  placeholder="http://127.0.0.1:8080"
                  ariaLabel="Proxy URL"
                  className="w-48 sm:w-64"
                  onCommit={(val) => updateField("proxy", val)}
                />
              </div>
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>
    </div>
  );
}
