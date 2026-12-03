import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import SafeEmailHtml from "./SafeEmailHtml";

afterEach(() => {
  cleanup();
});

describe("SafeEmailHtml", () => {
  it("renders a sandboxed iframe with allow-same-origin and strictly NO allow-scripts", () => {
    const onOpenLink = vi.fn();
    render(
      <SafeEmailHtml
        html="<p>Hello world</p>"
        hasRemoteImages={false}
        onOpenLink={onOpenLink}
      />,
    );

    const iframe = screen.getByTitle("Email message") as HTMLIFrameElement;
    const sandbox = iframe.getAttribute("sandbox") ?? "";
    expect(sandbox).toBe("allow-same-origin");
    expect(sandbox.includes("allow-scripts")).toBe(false);

    const srcDoc = iframe.getAttribute("srcdoc") ?? "";
    expect(srcDoc).toContain(
      "default-src 'none'; style-src 'unsafe-inline'; img-src data:;",
    );
    expect(srcDoc).not.toContain("img-src data: https:");
    expect(screen.queryByText(/Remote images blocked/i)).toBeNull();
  });

  it("shows remote images banner when hasRemoteImages is true and enables https images for that message on click", () => {
    const onOpenLink = vi.fn();
    const html =
      '<p>Newsletter</p><img alt="Hero" data-remote-src="https://cdn.example.com/hero.png">';

    render(
      <SafeEmailHtml
        html={html}
        hasRemoteImages={true}
        onOpenLink={onOpenLink}
      />,
    );

    const iframe = screen.getByTitle("Email message") as HTMLIFrameElement;
    const initialSrcDoc = iframe.getAttribute("srcdoc") ?? "";
    expect(initialSrcDoc).toContain("img-src data:;");
    expect(initialSrcDoc).toContain(
      'data-remote-src="https://cdn.example.com/hero.png"',
    );
    expect(initialSrcDoc).not.toContain(
      ' src="https://cdn.example.com/hero.png"',
    );

    expect(screen.getByText(/Remote images blocked/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Load remote images/i }));

    const updatedSrcDoc = iframe.getAttribute("srcdoc") ?? "";
    expect(updatedSrcDoc).toContain("img-src data: https:");
    expect(updatedSrcDoc).toContain(' src="https://cdn.example.com/hero.png"');
    expect(updatedSrcDoc).not.toContain("data-remote-src=");
    expect(screen.queryByText(/Remote images blocked/i)).toBeNull();
  });

  it("resets remote image opt-in when switching to a different HTML message", () => {
    const onOpenLink = vi.fn();
    const { rerender } = render(
      <SafeEmailHtml
        html='<img data-remote-src="https://a.example/1.png">'
        hasRemoteImages={true}
        onOpenLink={onOpenLink}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Load remote images/i }));
    expect(screen.queryByText(/Remote images blocked/i)).toBeNull();

    rerender(
      <SafeEmailHtml
        html='<img data-remote-src="https://b.example/2.png">'
        hasRemoteImages={true}
        onOpenLink={onOpenLink}
      />,
    );

    expect(screen.getByText(/Remote images blocked/i)).toBeTruthy();
    const iframe = screen.getByTitle("Email message") as HTMLIFrameElement;
    expect(iframe.getAttribute("srcdoc") ?? "").toContain("img-src data:;");
  });

  it("intercepts anchor clicks inside the iframe and routes hrefs to onOpenLink", () => {
    const onOpenLink = vi.fn();
    render(
      <SafeEmailHtml
        html='<p><a href="https://fastmail.com/docs">Read docs</a></p>'
        hasRemoteImages={false}
        onOpenLink={onOpenLink}
      />,
    );

    const iframe = screen.getByTitle("Email message") as HTMLIFrameElement;

    // jsdom does not populate iframe.contentDocument from srcDoc automatically;
    // seed the iframe document so the onLoad handler binds to a real DOM tree.
    const doc = iframe.contentDocument;
    expect(doc).not.toBeNull();
    doc!.open();
    doc!.write('<p><a href="https://fastmail.com/docs"><span>Read docs</span></a></p>');
    doc!.close();

    fireEvent.load(iframe);

    const span = doc!.querySelector("a span") as HTMLElement;
    expect(span).not.toBeNull();
    const clickEvent = new MouseEvent("click", {
      bubbles: true,
      cancelable: true,
    });
    span.dispatchEvent(clickEvent);

    expect(clickEvent.defaultPrevented).toBe(true);
    expect(onOpenLink).toHaveBeenCalledTimes(1);
    expect(onOpenLink).toHaveBeenCalledWith("https://fastmail.com/docs");
  });
});
