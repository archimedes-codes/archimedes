import { useState } from "react";
import type { ReactElement } from "react";
import { EyeIcon, EyeOffIcon, PlayIcon } from "lucide-react";
import {
  externalOpen,
  testSearchProvider,
  type AppSettings,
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

export interface WebSearchSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
}

interface TestResultState {
  testing: boolean;
  result: { hits: number } | { error: string } | null;
}

/** Where each Search provider's API key is minted. Keys are the provider ids the crate
 *  knows (`SEARCH_PROVIDERS`); a key here with no crate provider is dead code.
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
 *  link in a real browser would never see, but which cannot be verified from here. */
const PROVIDER_KEY_URLS: Record<string, string> = {
  brave: "https://api-dashboard.search.brave.com/app/keys",
  tavily: "https://app.tavily.com/home",
  perplexity: "https://docs.perplexity.ai/docs/getting-started/quickstart",
  // The row collects an INSTANCE URL, not a key — this is where a person stands
  // one up (and where the JSON API they are pointing at is documented).
  searxng: "https://docs.searxng.org/",
  keenable: "https://docs.keenable.ai/api-keys",
};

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
  keyUrl?: string;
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
          {keyUrl ? (
            // An External open (ADR 0051), NOT a `_blank` target: this app
            // installs no `on_new_window` handler, so wry denies the new-window
            // request and the link is a dead control. Same mechanism and same
            // appearance as the model-provider row in `ProviderSection.tsx` —
            // including passing no `cwd`, because these URLs are absolute. It is
            // not `OpenAnchor`, which threads a `cwd` from `useSpaceCwd()` and
            // would call `externalOpen(href, cwd)`; `SettingsPage.test.tsx` pins
            // the one-argument form.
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
          ) : null}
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
  keyUrl?: string;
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
              The row asks for a self-hosted instance rather than a key, so the
              destination is the SearXNG docs; the label stays "Get key" so the
              control reads the same in all five rows. */}
          {keyUrl ? (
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
          ) : null}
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
    <SettingsGroupCard>
      <div className="border-b border-border px-4 py-3">
        <div className="text-ui-base font-medium text-foreground">Web Search</div>
        <div className="mt-1 text-ui-base leading-6 text-foreground-subtle">
          Configure Search providers and proxy for web_search and fetch_content tools.
        </div>
      </div>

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

      <SettingsRow
        label="Default provider"
        description="Primary Search provider to query before fallback"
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
  );
}
