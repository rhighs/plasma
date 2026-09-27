/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import type { TextareaRenderable } from "@opentui/core"
import { testRender, useRenderer } from "@opentui/solid"
import { onCleanup } from "solid-js"
import { ConfigProvider } from "../../src/config"
import { Keymap } from "../../src/context/keymap"
import { Selection } from "../../src/util/selection"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

test("copy-on-select Ctrl+C after a transcript selection neither clears the prompt nor exits", async () => {
  const ran: string[] = []
  const writes: string[] = []
  let prompt: TextareaRenderable | undefined

  function Harness() {
    const renderer = useRenderer()
    const keymap = Keymap.use()
    const clipboard = {
      read: async () => undefined,
      write: async (text: string) => {
        writes.push(text)
        return "copied" as const
      },
    }
    onCleanup(
      keymap.intercept(
        "key",
        ({ event }) => Selection.handleSelectionKey(renderer, { show() {}, error() {} }, event, clipboard, true),
        { priority: 101 },
      ),
    )
    Keymap.createLayer(() => ({
      commands: [
        { id: "prompt.clear", run: () => void ran.push("prompt.clear") },
        { id: "app.exit", run: () => void ran.push("app.exit") },
      ],
    }))
    return (
      <box>
        <text>alpha beta gamma</text>
        <textarea ref={(value: TextareaRenderable) => (prompt = value)} initialValue="draft" focused />
      </box>
    )
  }

  const app = await testRender(
    () => (
      <ConfigProvider config={createTuiResolvedConfig()}>
        <Keymap.Provider>
          <Harness />
        </Keymap.Provider>
      </ConfigProvider>
    ),
    { width: 24, height: 4, kittyKeyboard: true },
  )
  try {
    await app.renderOnce()
    await app.mockMouse.drag(6, 0, 9, 0)
    expect(app.renderer.getSelection()?.getSelectedText()).toBe("beta")

    app.mockInput.pressCtrlC()
    expect(ran).toEqual([])
    expect(app.renderer.hasSelection).toBeFalse()
    expect(prompt?.plainText).toBe("draft")
    expect(writes).toEqual([])

    app.mockInput.pressCtrlC()
    expect(ran).toEqual(["prompt.clear"])
  } finally {
    app.renderer.destroy()
  }
})
