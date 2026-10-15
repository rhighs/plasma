import { afterEach, expect, test } from "bun:test"
import { normalizePromptContent, openEditor, openInEditor } from "../src/editor"

const editor = process.env.EDITOR
const visual = process.env.VISUAL

afterEach(() => {
  process.env.EDITOR = editor
  process.env.VISUAL = visual
})

function renderer() {
  return {
    suspend() {},
    resume() {},
    requestRender() {},
    currentRenderBuffer: { clear() {} },
  }
}

test("rejects when the external editor cannot start", async () => {
  delete process.env.VISUAL
  process.env.EDITOR = "supercode-editor-that-does-not-exist"

  await expect(openEditor({ value: "original", renderer: renderer() as never })).rejects.toThrow()
})

test("openInEditor runs the configured editor on the path", async () => {
  delete process.env.VISUAL
  process.env.EDITOR = "true"

  await expect(openInEditor({ path: "/tmp/supercode-skill/SKILL.md", renderer: renderer() as never })).resolves.toBe(
    true,
  )
})

test("openInEditor reports when no editor is configured", async () => {
  delete process.env.VISUAL
  delete process.env.EDITOR

  await expect(openInEditor({ path: "/tmp/supercode-skill/SKILL.md", renderer: renderer() as never })).resolves.toBe(
    false,
  )
})

test("normalizes a single trailing editor newline for one-line prompts", () => {
  expect(normalizePromptContent("hello\n")).toBe("hello")
  expect(normalizePromptContent("hello\r\n")).toBe("hello")
})

test("preserves multiline prompts that end with a newline", () => {
  expect(normalizePromptContent("hello\nworld\n")).toBe("hello\nworld\n")
})
