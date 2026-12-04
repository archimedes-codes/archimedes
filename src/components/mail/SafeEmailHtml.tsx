import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ImageOff } from "lucide-react";
import { Button } from "../ui/button";

export interface SafeEmailHtmlProps {
  html: string;
  hasRemoteImages: boolean;
  onOpenLink: (href: string) => void;
}

const DEFAULT_CSP =
  "default-src 'none'; style-src 'unsafe-inline'; img-src data:;";
const REMOTE_IMAGES_CSP =
  "default-src 'none'; style-src 'unsafe-inline'; img-src data: https:;";

function restoreRemoteImages(html: string): string {
  return html.replace(
    /\bdata-remote-src=(["'])(.*?)\1/gi,
    (_match, quote: string, url: string) => `src=${quote}${url}${quote}`,
  );
}

function buildSrcDoc(bodyHtml: string, csp: string): string {
  return [
    "<!doctype html>",
    "<html>",
    "<head>",
    '<meta charset="utf-8" />',
    `<meta http-equiv="Content-Security-Policy" content="${csp}" />`,
    "<style>",
    "html, body { margin: 0; padding: 0; font-family: system-ui, -apple-system, sans-serif; font-size: 13px; line-height: 1.5; background: transparent; word-wrap: break-word; overflow-wrap: break-word; }",
    "img { max-width: 100%; height: auto; }",
    "a { color: #0284c7; text-decoration: underline; }",
    "blockquote { margin: 0.5rem 0; padding-left: 0.75rem; border-left: 2px solid rgba(128,128,128,0.35); opacity: 0.85; }",
    "pre { overflow-x: auto; }",
    "</style>",
    "</head>",
    `<body>${bodyHtml}</body>`,
    "</html>",
  ].join("");
}

export default function SafeEmailHtml({
  html,
  hasRemoteImages,
  onOpenLink,
}: SafeEmailHtmlProps) {
  const [remoteLoaded, setRemoteLoaded] = useState(false);
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const onOpenLinkRef = useRef(onOpenLink);
  const detachListenerRef = useRef<(() => void) | null>(null);

  onOpenLinkRef.current = onOpenLink;

  useEffect(() => {
    setRemoteLoaded(false);
  }, [html]);

  useEffect(() => {
    return () => {
      detachListenerRef.current?.();
      detachListenerRef.current = null;
    };
  }, []);

  const doc = useMemo(() => {
    const bodyHtml = remoteLoaded ? restoreRemoteImages(html) : html;
    const csp = remoteLoaded ? REMOTE_IMAGES_CSP : DEFAULT_CSP;
    return buildSrcDoc(bodyHtml, csp);
  }, [html, remoteLoaded]);

  const handleLoad = useCallback(() => {
    detachListenerRef.current?.();
    detachListenerRef.current = null;

    const iframe = iframeRef.current;
    const contentDoc = iframe?.contentDocument;
    if (!iframe || !contentDoc) return;

    const onClick = (event: MouseEvent) => {
      const target = event.target as HTMLElement | null;
      const anchor = target?.closest?.("a[href]") as HTMLAnchorElement | null;
      if (!anchor) return;
      const href = anchor.getAttribute("href");
      if (!href) return;
      event.preventDefault();
      onOpenLinkRef.current(href);
    };

    contentDoc.addEventListener("click", onClick);
    detachListenerRef.current = () => {
      contentDoc.removeEventListener("click", onClick);
    };

    const scrollHeight =
      contentDoc.documentElement?.scrollHeight ||
      contentDoc.body?.scrollHeight ||
      0;
    if (scrollHeight > 0) {
      iframe.style.height = `${Math.max(scrollHeight, 48)}px`;
    }
  }, []);

  return (
    <div className="flex flex-col gap-2">
      {hasRemoteImages && !remoteLoaded ? (
        <div
          data-testid="remote-images-banner"
          className="flex items-center justify-between gap-2 rounded-md border border-border bg-surface px-2.5 py-1.5 text-ui-sm text-foreground-subtle"
        >
          <span className="flex items-center gap-1.5">
            <ImageOff className="size-3.5 shrink-0" />
            Remote images blocked
          </span>
          <Button
            type="button"
            variant="outline"
            size="xs"
            onClick={() => setRemoteLoaded(true)}
          >
            Load remote images
          </Button>
        </div>
      ) : null}
      <iframe
        ref={iframeRef}
        title="Email message"
        sandbox="allow-same-origin"
        srcDoc={doc}
        onLoad={handleLoad}
        className="w-full border-0 bg-transparent"
      />
    </div>
  );
}
