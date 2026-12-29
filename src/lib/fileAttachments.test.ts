import { describe, expect, it } from "vitest";
import {
  attachedFileInfoToComposerAttachment,
  attachFileBlocks,
  extractTrailingAttachedFilesBlock,
  fileTypeBadge,
  formatAttachedFileBlock,
  formatFileSize,
  hasSendableAttachments,
  INLINE_TEXT_MAX_BYTES,
  inspectDroppedFile,
  isFileAttachment,
  isImageAttachment,
  parsedAttachedFileToComposerAttachment,
  splitAttachedFiles,
} from "./fileAttachments";
import { buildResendText, extractEditableUserText } from "./transcriptRewind";
import type { ChatComposerAttachment } from "./chatAttachments";

describe("fileAttachments", () => {
  it("formats human-readable byte sizes and type badges", () => {
    expect(formatFileSize(0)).toBe("0 B");
    expect(formatFileSize(512)).toBe("512 B");
    expect(formatFileSize(1536)).toBe("1.5 KB");
    expect(formatFileSize(42 * 1024)).toBe("42 KB");
    expect(formatFileSize(2.5 * 1024 * 1024)).toBe("2.5 MB");

    expect(fileTypeBadge("schema.sql", "application/sql")).toBe("SQL");
    expect(fileTypeBadge("report.pdf", "application/pdf")).toBe("PDF");
    expect(fileTypeBadge("Makefile", "text/plain")).toBe("PLAIN");
    expect(fileTypeBadge("blob", "application/octet-stream")).toBe("FILE");
  });

  it("distinguishes image vs file attachments and sendability without imageCapable", () => {
    const img: ChatComposerAttachment = {
      id: "i1",
      filename: "shot.png",
      mimeType: "image/png",
      sizeBytes: 100,
      objectUrl: "blob:1",
    };
    const file = attachedFileInfoToComposerAttachment({
      path: "/tmp/notes.md",
      name: "notes.md",
      sizeBytes: 24,
      mimeType: "text/markdown",
      kind: "text",
      textContent: "# Hi\n",
      truncated: false,
    });

    expect(isImageAttachment(img)).toBe(true);
    expect(isFileAttachment(img)).toBe(false);
    expect(isImageAttachment(file)).toBe(false);
    expect(isFileAttachment(file)).toBe(true);

    expect(hasSendableAttachments([img], false)).toBe(false);
    expect(hasSendableAttachments([img], true)).toBe(true);
    expect(hasSendableAttachments([file], false)).toBe(true);
  });

  it("round-trips small text, truncated large text, and binary attached_file blocks safely", () => {
    const small = attachedFileInfoToComposerAttachment({
      path: '/home/u/docs/a"b.sql',
      name: 'a"b.sql',
      sizeBytes: 48,
      mimeType: "application/sql",
      kind: "text",
      textContent: "SELECT '</attached_file>';\n$not-a-skill",
      truncated: false,
    });
    const large = attachedFileInfoToComposerAttachment({
      path: "/var/log/server.log",
      name: "server.log",
      sizeBytes: 2 * 1024 * 1024,
      mimeType: "text/plain",
      kind: "text",
      textContent: "line 1\nline 2",
      truncated: true,
    });
    const pdf = attachedFileInfoToComposerAttachment({
      path: "/home/u/report.pdf",
      name: "report.pdf",
      sizeBytes: 850_000,
      mimeType: "application/pdf",
      kind: "binary",
      textContent: null,
      truncated: false,
    });

    const wire = attachFileBlocks("Please review these", [small, large, pdf]);
    expect(wire).toContain("&lt;/attached_file>");

    const parsed = splitAttachedFiles(wire);
    expect(parsed.text).toBe("Please review these");
    expect(parsed.files).toHaveLength(3);

    expect(parsed.files[0]).toMatchObject({
      name: 'a"b.sql',
      path: '/home/u/docs/a"b.sql',
      mimeType: "application/sql",
      sizeBytes: 48,
      kind: "text",
      truncated: false,
      previewText: "SELECT '</attached_file>';\n$not-a-skill",
    });

    expect(parsed.files[1]).toMatchObject({
      name: "server.log",
      path: "/var/log/server.log",
      kind: "text",
      truncated: true,
      previewText: "line 1\nline 2",
    });
    expect(parsed.files[1]?.rawBody).toContain(
      "Read the full file at /var/log/server.log",
    );

    expect(parsed.files[2]).toMatchObject({
      name: "report.pdf",
      path: "/home/u/report.pdf",
      mimeType: "application/pdf",
      sizeBytes: 850_000,
      kind: "binary",
      truncated: false,
      previewText: undefined,
    });
    expect(parsed.files[2]?.rawBody).toContain("Binary file attached: report.pdf");

    // Round-trip through rewind helpers
    expect(extractEditableUserText(wire)).toBe("Please review these");
    expect(buildResendText(wire)).toBe(wire);
    expect(extractTrailingAttachedFilesBlock(wire)).not.toBeNull();

    // File-only message leaves editable text empty (no raw XML in composer)
    const fileOnly = attachFileBlocks("", [pdf]);
    expect(splitAttachedFiles(fileOnly).text).toBe("");
    expect(extractEditableUserText(fileOnly)).toBe("");
    expect(buildResendText(fileOnly)).toBe(fileOnly);

    const restored = parsedAttachedFileToComposerAttachment(parsed.files[0]!);
    expect(formatAttachedFileBlock(restored)).toBe(formatAttachedFileBlock(small));
  });

  it("round-trips literal attached_file tags and ampersands without changing the preview", () => {
    const original =
      'literal &lt;/attached_file> & <attached_file data-x="1"> &amp;';
    const attachment = attachedFileInfoToComposerAttachment({
      path: "/tmp/literal.txt",
      name: "literal.txt",
      sizeBytes: original.length,
      mimeType: "text/plain",
      kind: "text",
      textContent: original,
      truncated: false,
    });

    const wire = formatAttachedFileBlock(attachment);
    const parsed = splitAttachedFiles(wire);

    expect(parsed.files).toHaveLength(1);
    expect(parsed.files[0]?.previewText).toBe(original);
    expect(parsed.files[0]?.rawBody).toBe(original);
    expect(
      formatAttachedFileBlock(
        parsedAttachedFileToComposerAttachment(parsed.files[0]!),
      ),
    ).toBe(wire);
  });

  it("inspectDroppedFile classifies small text, large text, and binary browser Files", async () => {
    const smallFile = new File(["hello world\n"], "notes.txt", {
      type: "text/plain",
    });
    const smallAtt = await inspectDroppedFile(smallFile);
    expect(smallAtt.kind).toBe("file");
    expect(smallAtt.contentKind).toBe("text");
    expect(smallAtt.textContent).toBe("hello world\n");
    expect(smallAtt.truncated).toBe(false);

    const bigText = "line-of-log-output\n".repeat(
      Math.ceil(INLINE_TEXT_MAX_BYTES / 19) + 20,
    );
    const largeFile = new File([bigText], "app.log", { type: "text/plain" });
    const largeAtt = await inspectDroppedFile(largeFile);
    expect(largeAtt.contentKind).toBe("text");
    expect(largeAtt.truncated).toBe(true);
    expect((largeAtt.textContent ?? "").length).toBeGreaterThan(0);
    expect((largeAtt.textContent ?? "").length).toBeLessThanOrEqual(4096);

    const pdfFile = new File([new Uint8Array([0x25, 0x50, 0x44, 0x46])], "doc.pdf", {
      type: "application/pdf",
    });
    const pdfAtt = await inspectDroppedFile(pdfFile);
    expect(pdfAtt.contentKind).toBe("binary");
    expect(pdfAtt.textContent).toBeUndefined();

    const binFile = new File([new Uint8Array([0x61, 0x00, 0x62])], "raw.dat");
    const binAtt = await inspectDroppedFile(binFile);
    expect(binAtt.contentKind).toBe("binary");
  });
});
