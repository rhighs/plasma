/** @jsxImportSource @opentui/solid */
import type { PermissionRequest } from "@supercode/client"
import { DiffRenderable, type Renderable, type TextareaRenderable } from "@opentui/core"
import { testRender, type JSX } from "@opentui/solid"
import { expect, test } from "bun:test"
import { createSignal, onMount } from "solid-js"
import { ConfigProvider } from "../../../src/config"
import { ClientProvider } from "../../../src/context/client"
import { DataProvider, useData, type FormWithLocation } from "../../../src/context/data"
import { Keymap } from "../../../src/context/keymap"
import { InteractivityProvider } from "../../../src/context/interactivity"
import { LocationProvider } from "../../../src/context/location"
import { ThemeProvider } from "../../../src/context/theme"
import { FormPrompt, FORM_MODE } from "../../../src/routes/session/form"
import { PermissionPrompt } from "../../../src/routes/session/permission"
import { ToastProvider } from "../../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../../fixture/fixture"
import { createApi, createEventStream, createFetch, json } from "../../fixture/tui-client"
import { TestTuiContexts } from "../../fixture/tui-environment"
import { createTuiResolvedConfig } from "../../fixture/tui-runtime"

async function mountPanes(root: string, render: () => JSX.Element, parentID?: string) {
  const [active, setActive] = createSignal(false)
  const replies: unknown[] = []
  const cancellations: string[] = []
  const interrupts: string[] = []
  const submissions: string[] = []
  const ready = Promise.withResolvers<void>()
  let peer!: TextareaRenderable
  let keymap!: Keymap
  const transport = createFetch((url, request) => {
    if (url.pathname === "/api/session/ses_scoped")
      return json({
        data: {
          id: "ses_scoped",
          parentID,
          title: "Scoped session",
          projectID: "proj_test",
          location: { directory: root },
          cost: 0,
          tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
          time: { created: 0, updated: 0 },
        },
      })
    if (url.pathname.endsWith("/reply"))
      return request.json().then((body) => {
        replies.push(body)
        return new Response(null, { status: 204 })
      })
    if (url.pathname.endsWith("/cancel") || (request.method === "DELETE" && url.pathname.includes("/form/"))) {
      cancellations.push(url.pathname)
      return new Response(null, { status: 204 })
    }
    if (url.pathname.endsWith("/interrupt")) {
      interrupts.push(url.pathname)
      return json({ interrupted: true })
    }
  }, createEventStream())

  function Panes() {
    const data = useData()
    keymap = Keymap.use()
    onMount(() => void data.session.sync("ses_scoped").then(ready.resolve, ready.reject))
    return (
      <box>
        <InteractivityProvider enabled={!active()}>
          <textarea
            ref={(value) => (peer = value)}
            focused={!active()}
            initialValue="peer"
            onSubmit={() => submissions.push(peer.plainText)}
          />
        </InteractivityProvider>
        <InteractivityProvider enabled={active()}>{render()}</InteractivityProvider>
      </box>
    )
  }

  const app = await testRender(
    () => (
      <TestTuiContexts directory={root} paths={{ home: root, state: root, worktree: root }}>
        <ConfigProvider config={createTuiResolvedConfig({ animations: false })}>
          <Keymap.Provider>
            <ClientProvider api={createApi(transport.fetch)}>
              <DataProvider directory={root}>
                <LocationProvider>
                  <ThemeProvider source={emptyThemeSource}>
                    <ToastProvider>
                      <Panes />
                    </ToastProvider>
                  </ThemeProvider>
                </LocationProvider>
              </DataProvider>
            </ClientProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 90, height: 24, kittyKeyboard: true },
  )
  app.renderer.start()
  await ready.promise
  await app.renderOnce()
  return { app, setActive, replies, cancellations, interrupts, submissions, peer, keymap }
}

function form(fields: FormWithLocation["fields"]): FormWithLocation {
  return { id: "frm_scoped", sessionID: "ses_scoped", title: "Scoped form", fields }
}

const request = {
  id: "per_scoped",
  sessionID: "ses_scoped",
  action: "shell",
  resources: ["echo scoped"],
} satisfies PermissionRequest

test("an inactive form leaves Enter, navigation, and paste with the focused peer", async () => {
  await using tmp = await tmpdir()
  const panes = await mountPanes(tmp.path, () => (
    <FormPrompt
      form={form([
        {
          key: "target",
          type: "string",
          options: [
            { value: "staging", label: "Staging" },
            { value: "production", label: "Production" },
          ],
        },
      ])}
    />
  ))
  try {
    expect(panes.keymap.mode.current()).toBe("base")
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(panes.peer.id)
    panes.app.mockInput.pressEnter()
    panes.app.mockInput.pressArrow("down")
    panes.app.mockInput.pressKey("2")
    panes.app.mockInput.pressEscape()
    await panes.app.mockInput.pasteBracketedText(" pasted")
    expect(panes.submissions).toEqual(["peer"])
    expect(panes.peer.plainText).toContain("pasted")
    expect(panes.replies).toEqual([])
    expect(panes.cancellations).toEqual([])

    panes.setActive(true)
    expect(panes.keymap.mode.current()).toBe(FORM_MODE)
    panes.app.mockInput.pressEnter()
    await panes.app.waitFor(() => panes.replies.length === 1)
    expect(panes.replies).toEqual([{ answer: { target: "staging" } }])
  } finally {
    panes.app.renderer.destroy()
  }
})

test("a form textarea mounts inactive and restores its draft focus after scope and modal changes", async () => {
  await using tmp = await tmpdir()
  const panes = await mountPanes(tmp.path, () => <FormPrompt form={form([{ key: "notes", type: "string" }])} />)
  try {
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(panes.peer.id)
    panes.setActive(true)
    const input = panes.app.renderer.currentFocusedEditor
    expect(input).not.toBeNull()
    expect(input?.id).not.toBe(panes.peer.id)
    await panes.app.mockInput.typeText("draft answer")

    const pop = panes.keymap.mode.push("modal")
    expect(panes.app.renderer.currentFocusedEditor).toBeNull()
    panes.setActive(false)
    panes.setActive(true)
    expect(panes.keymap.mode.current()).toBe("modal")
    expect(panes.app.renderer.currentFocusedEditor).toBeNull()
    pop()
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(input?.id)

    panes.setActive(false)
    input?.focus()
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(panes.peer.id)
    await panes.app.mockInput.typeText(" other")
    await panes.app.mockInput.pasteBracketedText(" pane")
    panes.app.mockInput.pressEnter()
    expect(panes.submissions).toHaveLength(1)
    expect(input?.plainText).toBe("draft answer")
    expect(panes.replies).toEqual([])

    panes.setActive(true)
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(input?.id)
    panes.app.mockInput.pressEnter()
    panes.app.mockInput.pressEnter()
    await panes.app.waitFor(() => panes.replies.length === 1)
    expect(panes.replies).toEqual([{ answer: { notes: "draft answer" } }])
  } finally {
    panes.app.renderer.destroy()
  }
})

test("inactive custom forms cannot intercept a peer using the same form mode", async () => {
  await using tmp = await tmpdir()
  const panes = await mountPanes(tmp.path, () => (
    <FormPrompt
      form={form([{ key: "target", type: "string", options: [{ value: "staging", label: "Staging" }], custom: true }])}
    />
  ))
  try {
    panes.setActive(true)
    panes.app.mockInput.pressArrow("down")
    panes.setActive(false)
    const pop = panes.keymap.mode.push(FORM_MODE)
    await panes.app.mockInput.typeText(" typed")
    await panes.app.mockInput.pasteBracketedText(" pasted")
    panes.app.mockInput.pressEnter()
    await panes.app.renderOnce()
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(panes.peer.id)
    expect(panes.submissions).toHaveLength(1)
    expect(panes.peer.plainText).toContain("typed")
    expect(panes.peer.plainText).toContain("pasted")
    expect(panes.app.captureCharFrame()).toContain("Type your own answer")
    expect(panes.replies).toEqual([])
    pop()

    panes.setActive(true)
    await panes.app.mockInput.typeText("production target")
    await panes.app.waitFor(() => panes.app.renderer.currentFocusedEditor?.plainText === "production target")
    panes.setActive(false)
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(panes.peer.id)
    panes.setActive(true)
    expect(panes.app.renderer.currentFocusedEditor?.plainText).toBe("production target")
    panes.app.mockInput.pressEnter()
    await panes.app.waitFor(() => panes.replies.length === 1)
    expect(panes.replies).toEqual([{ answer: { target: "production target" } }])
  } finally {
    panes.app.renderer.destroy()
  }
})

test("permission layers leave the focused peer's Enter and navigation alone until activated", async () => {
  await using tmp = await tmpdir()
  const panes = await mountPanes(tmp.path, () => <PermissionPrompt request={request} />)
  try {
    const frame = panes.app.captureCharFrame()
    const lines = frame.split("\n")
    expect(lines.find((line) => line.includes("permission required"))?.startsWith("  ")).toBe(true)
    expect(lines.filter((line) => line.trim() === "─".repeat(90))).toHaveLength(2)
    expect(frame).toContain("actions")
    expect(frame).toContain("Allow once")
    expect(frame).toContain("Reject")
    expect(frame).toContain("enter allow once")
    expect(frame).toContain("↑/↓ choose")
    expect(frame).not.toContain("△")
    expect(frame).not.toContain("┃")

    panes.app.mockInput.pressEnter()
    panes.app.mockInput.pressArrow("right")
    panes.app.mockInput.pressEscape()
    expect(panes.submissions).toEqual(["peer"])
    expect(panes.replies).toEqual([])
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(panes.peer.id)

    panes.setActive(true)
    panes.app.mockInput.pressEnter()
    await panes.app.waitFor(() => panes.replies.length === 1)
    expect(panes.replies).toEqual([{ decision: "once" }])
    expect(panes.submissions).toHaveLength(1)
  } finally {
    panes.app.renderer.destroy()
  }
})

test("Esc on a subagent's permission rejects it without sending an interrupt", async () => {
  await using tmp = await tmpdir()
  const panes = await mountPanes(tmp.path, () => <PermissionPrompt request={request} />, "ses_parent")
  try {
    panes.setActive(true)
    panes.app.mockInput.pressEscape()
    await panes.app.waitFor(() => panes.replies.length === 1)
    expect(panes.replies).toEqual([{ decision: "reject" }])
    expect(panes.interrupts).toEqual([])
    expect(panes.app.captureCharFrame()).not.toContain("tell Supercode what to do differently")
  } finally {
    panes.app.renderer.destroy()
  }
})

test("Esc on a subagent's question cancels it without sending an interrupt", async () => {
  await using tmp = await tmpdir()
  const panes = await mountPanes(
    tmp.path,
    () => (
      <FormPrompt form={form([{ key: "target", type: "string", options: [{ value: "staging", label: "Staging" }] }])} />
    ),
    "ses_parent",
  )
  try {
    panes.setActive(true)
    panes.app.mockInput.pressEscape()
    await panes.app.waitFor(() => panes.cancellations.length === 1)
    expect(panes.cancellations).toEqual(["/api/session/ses_scoped/form/frm_scoped"])
    expect(panes.interrupts).toEqual([])
  } finally {
    panes.app.renderer.destroy()
  }
})

test("permission rejection text keeps its draft and regains focus when its scope resumes", async () => {
  await using tmp = await tmpdir()
  const panes = await mountPanes(tmp.path, () => <PermissionPrompt request={request} />, "ses_parent")
  try {
    panes.setActive(true)
    panes.app.mockInput.pressArrow("right")
    panes.app.mockInput.pressEnter()
    await panes.app.waitForFrame((frame) => frame.includes("reject permission"))
    const input = panes.app.renderer.currentFocusedEditor
    expect(input).not.toBeNull()
    await panes.app.mockInput.typeText("choose another command")

    panes.setActive(false)
    panes.app.mockInput.pressEnter()
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(panes.peer.id)
    expect(panes.submissions).toEqual(["peer"])
    expect(panes.replies).toEqual([])
    expect(input?.plainText).toBe("choose another command")

    panes.setActive(true)
    expect(panes.app.renderer.currentFocusedEditor?.id).toBe(input?.id)
    panes.app.mockInput.pressEnter()
    await panes.app.waitFor(() => panes.replies.length === 1)
    expect(panes.replies).toEqual([{ decision: "reject", message: "choose another command" }])
  } finally {
    panes.app.renderer.destroy()
  }
})

test("a large new-file diff in a permission prompt mounts only the chunks near its viewport", async () => {
  await using tmp = await tmpdir()
  const added = Array.from({ length: 5_000 }, (_, index) => `+line ${index}`)
  const patch = `--- /dev/null\n+++ b/big.ts\n@@ -0,0 +1,5000 @@\n${added.join("\n")}\n`
  const panes = await mountPanes(tmp.path, () => (
    <PermissionPrompt
      request={{
        id: "per_big",
        sessionID: "ses_scoped",
        action: "edit",
        resources: ["big.ts"],
        metadata: { files: [{ patch }] },
      }}
    />
  ))
  const mounted = () => {
    const find = (node: Renderable): DiffRenderable[] =>
      node instanceof DiffRenderable ? [node] : node.getChildren().flatMap(find)
    return find(panes.app.renderer.root).reduce((total, node) => total + node.diff.split("\n").length, 0)
  }
  try {
    await panes.app.waitForFrame((frame) => frame.includes("line 0"))
    expect(mounted()).toBeGreaterThan(0)
    expect(mounted()).toBeLessThan(1_000)
  } finally {
    panes.app.renderer.destroy()
  }
})
