import { describe, expect, it } from "vitest";
import type { Attachment } from "../../../features/sessions/model/session";
import {
  ATTACHMENT_ONLY_PROMPT,
  attachmentPathText,
  promptBlocks,
} from "../../../features/sessions/model/attachments";
import { buildClaudeUserMessage } from "../providers/claude/claudeProtocol";

const document: Attachment = {
  id: "document",
  name: "report.pdf",
  mimeType: "application/pdf",
  kind: "file",
  size: 100,
  path: "/tmp/report.pdf",
};

const image: Attachment = {
  id: "image",
  name: "screenshot.png",
  mimeType: "image/png",
  kind: "image",
  size: 3,
  data: "YWJj",
  path: "/tmp/screenshot.png",
};

const folder: Attachment = {
  id: "folder",
  name: "reports",
  mimeType: "inode/directory",
  kind: "file",
  size: 4096,
  path: "/tmp/reports",
};

function claudeContent(text: string, attachments: Attachment[]) {
  const result = buildClaudeUserMessage({ text, attachments });
  return (result.message as { content: unknown[] }).content;
}

describe("native file attachment formats", () => {
  it("keeps ACP documents as resource links", () => {
    expect(promptBlocks("", [document])).toEqual([
      { type: "text", text: ATTACHMENT_ONLY_PROMPT },
      {
        type: "resource_link",
        uri: "file:///tmp/report.pdf",
        name: "report.pdf",
        mimeType: "application/pdf",
        size: 100,
      },
    ]);
    expect(promptBlocks("look", [image])[1]).toMatchObject({
      type: "image",
      mimeType: "image/png",
      data: "YWJj",
    });
  });

  it("sends a folder as its path, never as a resource link", () => {
    const expected = [
      {
        type: "text",
        text: 'Attached folder (list or read the files inside from this path): "/tmp/reports"',
      },
    ];
    expect(promptBlocks("", [folder])).toEqual([
      { type: "text", text: ATTACHMENT_ONLY_PROMPT },
      ...expected,
    ]);
  });

  it("gives a folder to Claude and OpenCode as a path they can read", () => {
    const folderText = expect.stringContaining("Attached folder");
    expect(claudeContent("look", [folder])).toEqual([
      { type: "text", text: "look" },
      { type: "text", text: folderText },
    ]);
    expect(promptBlocks("look", [folder])).toEqual([
      { type: "text", text: "look" },
      { type: "text", text: folderText },
    ]);
  });

});

describe("attachment-only turns", () => {
  it("tells the model to read the attachments in the light of the conversation", () => {
    expect(claudeContent("", [document])[0]).toEqual({
      type: "text",
      text: ATTACHMENT_ONLY_PROMPT,
    });
    expect(promptBlocks("", [document])[0]).toEqual({
      type: "text",
      text: ATTACHMENT_ONLY_PROMPT,
    });
    expect(promptBlocks("", [document])[0]).toEqual({
      type: "text",
      text: expect.stringContaining(ATTACHMENT_ONLY_PROMPT),
    });
  });

  it("treats a whitespace-only draft as no text at all", () => {
    expect(claudeContent("  ", [document])[0]).toEqual({
      type: "text",
      text: ATTACHMENT_ONLY_PROMPT,
    });
  });

  it("leaves a real message, and a turn with nothing attached, untouched", () => {
    expect(claudeContent("Review", [document])[0]).toEqual({
      type: "text",
      text: "Review",
    });
    // No attachment means no stand-in, so a bare turn stays bare.
    expect(promptBlocks("")).toEqual([]);
    expect(promptBlocks("   ")).toEqual([]);
    expect(claudeContent("", [])).toEqual([]);
  });
});

describe("file paths in native harness prompts", () => {
  it.each([
    ["report.pdf", "application/pdf", "file"],
    ["transcript.md", "text/markdown", "file"],
    ["server.log", "text/plain", "file"],
    ["recording.wav", "audio/wav", "audio"],
    ["archive.zip", "application/zip", "file"],
  ] as const)(
    "delivers %s in Claude and ACP prompts",
    (name, mimeType, kind) => {
      const file = { ...document, name, mimeType, kind, path: `/tmp/${name}` };
      const expected = `Attached file (read from disk): ${JSON.stringify(file.path)}`;
      expect(claudeContent("", [file])).toEqual([
        { type: "text", text: ATTACHMENT_ONLY_PROMPT },
        { type: "text", text: expected },
      ]);
    },
  );

  it("preserves native images alongside documents without duplicate path inputs", () => {
    expect(claudeContent("Review", [image, document])).toEqual([
      { type: "text", text: "Review" },
      {
        type: "image",
        source: { type: "base64", media_type: "image/png", data: "YWJj" },
      },
      {
        type: "text",
        text: 'Attached file (read from disk): "/tmp/report.pdf"',
      },
    ]);
  });

  it.each([
    { ...image, data: undefined, size: 21 * 1024 * 1024 },
    {
      ...image,
      name: "drawing.svg",
      mimeType: "image/svg+xml",
      path: "/tmp/drawing.svg",
    },
  ])("falls back for an image that cannot be embedded: $name", (file) => {
    expect(claudeContent("", [file])).toEqual([
      { type: "text", text: ATTACHMENT_ONLY_PROMPT },
      { type: "text", text: attachmentPathText(file) },
    ]);
  });

  it.each([
    '/tmp/Quarterly "report" #1.pdf',
    "C:\\Users\\User Name\\report.pdf",
    "/tmp/東京\nreport.pdf",
  ])("quotes the exact path including special characters: %s", (path) => {
    const text = attachmentPathText({ ...document, path });
    expect(JSON.parse(text.slice(text.indexOf(": ") + 2))).toBe(path);
  });
  it("reports a missing source instead of silently dropping an attachment", () => {
    const files = [{ ...document, path: undefined }];
    const builders = [
      () => claudeContent("Review", files),
      () => promptBlocks("Review", files),
    ];
    for (const build of builders)
      expect(build).toThrow(/report\.pdf.*no local file path/);
  });
});
