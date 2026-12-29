// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { AttachedFileCard } from "./AttachedFileCard";
import MessageBubble from "../MessageBubble";
import {
  attachedFileInfoToComposerAttachment,
  attachFileBlocks,
} from "../../lib/fileAttachments";

describe("AttachedFileCard & MessageBubble attached files", () => {
  it("renders a text file card with expandable preview and hides raw XML from the user bubble", () => {
    const fileAtt = attachedFileInfoToComposerAttachment({
      path: "/home/u/proj/schema.sql",
      name: "schema.sql",
      sizeBytes: 1536,
      mimeType: "application/sql",
      kind: "text",
      textContent: "CREATE TABLE items (id INT);\n",
      truncated: false,
    });
    const wireText = attachFileBlocks("Please check this schema", [fileAtt]);

    render(
      <MessageBubble
        message={{ kind: "user", text: wireText, at: 1000 }}
      />,
    );

    // User prose bubble is clean — no raw `<attached_file>` XML leaks in.
    const band = screen.getByTestId("user-band");
    expect(band.textContent).toBe("Please check this schema");

    // Card renders filename, type badge, and human size.
    const card = screen.getByTestId("attached-file-card");
    expect(card.textContent).toContain("schema.sql");
    expect(card.textContent).toContain("SQL");
    expect(card.textContent).toContain("1.5 KB");

    // Preview is collapsed by default and toggles open on click.
    expect(screen.queryByTestId("attached-file-preview")).toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: "Toggle preview for schema.sql" }),
    );
    expect(screen.getByTestId("attached-file-preview").textContent).toBe(
      "CREATE TABLE items (id INT);\n",
    );
  });

  it("renders a binary file card cleanly without an expand toggle, and omits empty prose band for file-only messages", () => {
    const pdfAtt = attachedFileInfoToComposerAttachment({
      path: "/home/u/docs/report.pdf",
      name: "report.pdf",
      sizeBytes: 850_000,
      mimeType: "application/pdf",
      kind: "binary",
      textContent: null,
      truncated: false,
    });
    const wireText = attachFileBlocks("", [pdfAtt]);

    render(
      <MessageBubble
        message={{ kind: "user", text: wireText, at: 1000 }}
      />,
    );

    expect(screen.queryByTestId("user-band")).toBeNull();
    const card = screen.getByTestId("attached-file-card");
    expect(card.textContent).toContain("report.pdf");
    expect(card.textContent).toContain("PDF");
    expect(card.textContent).toContain("830 KB");
    expect(screen.queryByRole("button", { name: /Toggle preview/ })).toBeNull();
  });

  it("shows a preview indicator on truncated large text files", () => {
    render(
      <AttachedFileCard
        file={{
          name: "server.log",
          path: "/var/log/server.log",
          mimeType: "text/plain",
          sizeBytes: 2 * 1024 * 1024,
          kind: "text",
          truncated: true,
          previewText: "INFO started",
          rawBody: "[Showing first 12 B of 2.0 MB.]\nINFO started",
        }}
      />,
    );
    const card = screen.getByTestId("attached-file-card");
    expect(card.textContent).toContain("LOG");
    expect(card.textContent).toContain("2.0 MB");
    expect(card.textContent).toContain("preview");
  });
});
