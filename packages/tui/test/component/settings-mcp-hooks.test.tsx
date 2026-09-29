/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { markSelected } from "../fixture/selection"
import type { ConfigEntry, JsonValue, McpServer } from "@supercode/client"
import { expect, test } from "bun:test"
import { ConfigProvider } from "../../src/config"
import { SettingsPage, TABS } from "../../src/component/settings/page"
import { ClientProvider } from "../../src/context/client"
import { DataProvider } from "../../src/context/data"
import { Keymap } from "../../src/context/keymap"
import { RouteProvider, type Route } from "../../src/context/route"
import { ThemeProvider } from "../../src/context/theme"
import { DialogProvider } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { createApi, createFetch, json } from "../fixture/tui-client"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

type Opts = {
  focus: string
  global?: { [key: string]: JsonValue }
  entries?: ConfigEntry[]
  servers?: McpServer[]
  onPatch?: (servers: McpServer[], body: Record<string, unknown>) => void
}

async function setup(opts: Opts) {
  const tmp = await tmpdir()
  const patches: Record<string, unknown>[] = []
  const calls: string[] = []
  const global = { ...opts.global }
  const servers = [...(opts.servers ?? [])]
  const api = createApi(
    createFetch(async (url, req) => {
      if (url.pathname === "/api/config") return json(opts.entries ?? [])
      if (url.pathname === "/api/experimental/config/global") return json(global)
      if (url.pathname === "/api/mcp") return json({ location: { directory: tmp.path }, data: servers })
      const m = url.pathname.match(/^\/api\/experimental\/mcp\/([^/]+)\/(connect|disconnect)$/)
      if (m) {
        calls.push(`${m[2]} ${m[1]}`)
        return new Response(null, { status: 204 })
      }
      if (url.pathname === "/api/experimental/config" && req.method === "PATCH") {
        const body = (await req.json()) as Record<string, unknown>
        patches.push(body)
        Object.assign(global, body)
        opts.onPatch?.(servers, body)
        return new Response(null, { status: 204 })
      }
    }).fetch,
  )
  const service = { get: async () => ({}), update: async () => ({}) }
  const initial: Route = { type: "settings", focus: opts.focus, back: { type: "home" } }
  const app = await testRender(
    () => (
      <TestTuiContexts directory={tmp.path} paths={{ state: tmp.path }}>
        <ConfigProvider config={createTuiResolvedConfig({})} service={service}>
          <RouteProvider initialRoute={initial}>
            <ClientProvider api={api}>
              <DataProvider directory={tmp.path}>
                <ThemeProvider source={emptyThemeSource}>
                  <Keymap.Provider>
                    <ToastProvider>
                      <DialogProvider>
                        <SettingsPage tabs={TABS} />
                      </DialogProvider>
                    </ToastProvider>
                  </Keymap.Provider>
                </ThemeProvider>
              </DataProvider>
            </ClientProvider>
          </RouteProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 120, height: 36, kittyKeyboard: true },
  )
  app.renderer.start()
  await app.waitForFrame((frame) => frame.includes("type to search"))
  await Bun.sleep(5)
  const line = (text: string) =>
    markSelected(app.captureSpans())
      .split("\n")
      .find((l) => l.includes(text)) ?? ""
  const until = (fn: (frame: string) => boolean) => app.waitForFrame(() => fn(markSelected(app.captureSpans())))
  return {
    ...app,
    patches,
    calls,
    line,
    until,
    async to(label: string) {
      for (let i = 0; i < 20 && !line(`▸ ${label}`); i++) {
        app.mockInput.pressArrow("down")
        await app.renderOnce()
      }
      expect(line(`▸ ${label}`)).toContain(label)
    },
    async type(text: string) {
      app.mockInput.pressEnter()
      await Bun.sleep(10)
      await app.mockInput.typeText(text)
      await Bun.sleep(5)
      app.mockInput.pressEnter()
      await app.renderOnce()
    },
    async [Symbol.asyncDispose]() {
      app.renderer.destroy()
      await tmp[Symbol.asyncDispose]()
    },
  }
}

test("adding a BeforeTool hook sends hooks.BeforeTool with the new handler appended", async () => {
  await using app = await setup({
    focus: "hooks",
    global: { hooks: { BeforeTool: [{ command: "echo one" }] } },
  })
  await app.until((f) => f.includes("[Hooks]") && f.includes("echo one"))
  expect(app.line("echo one")).toContain("matches all")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("New hook"))
  expect(app.line("Event")).toContain("BeforeTool")
  await app.to("Command")
  await app.type("echo two")
  await app.until(() => app.line("Command").includes("echo two"))
  await app.to("Matcher")
  await app.type("bash")
  await app.until(() => app.line("Matcher").includes("bash"))
  await app.to("Save")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("echo two") && f.includes("+ Add hook"))
  expect(app.patches).toEqual([
    { hooks: { BeforeTool: [{ command: "echo one" }, { command: "echo two", matcher: "bash" }] } },
  ])
})

test("an empty hook command blocks Save with an inline error", async () => {
  await using app = await setup({ focus: "hooks.add" })
  await app.until((f) => f.includes("▸ + Add hook"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("New hook"))
  await app.to("Save")
  app.mockInput.pressEnter()
  await app.until(() => app.line("Command").includes("Command is required"))
  expect(app.patches).toEqual([])
})

test("project hook handlers are read-only rows marked from project", async () => {
  await using app = await setup({
    focus: "hooks",
    global: { hooks: { AfterTool: [{ command: "echo global" }] } },
    entries: [
      { type: "document", path: "/g/supercode.json", info: { hooks: { AfterTool: [{ command: "echo global" }] } } },
      { type: "document", path: "/p/supercode.json", info: { hooks: { AfterTool: [{ command: "echo proj" }] } } },
    ],
  })
  await app.until((f) => f.includes("echo proj"))
  expect(app.line("echo proj")).toContain("from project")
  expect(app.line("echo global")).not.toContain("from project")
  await app.to("echo proj")
  app.mockInput.pressEnter()
  await app.renderOnce()
  expect(app.captureCharFrame()).not.toContain("AfterTool hook")
})

test("adding a local MCP server sends mcp.servers.<name> and the row shows its status after reload", async () => {
  await using app = await setup({
    focus: "mcp.add",
    onPatch: (servers) => servers.push({ name: "files", status: { status: "connected" }, scope: "global" }),
  })
  await app.until((f) => f.includes("▸ + Add MCP server"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("New MCP server"))
  await app.to("Name")
  await app.type("files")
  await app.until(() => app.line("Name").includes("files"))
  await app.to("Command")
  await app.type('npx -y "my server"')
  await app.until(() => app.line("Command").includes("npx"))
  await app.to("Save")
  app.mockInput.pressEnter()
  await app.until(() => app.line("files").includes("ready · global"))
  expect(app.patches).toEqual([{ mcp: { servers: { files: { type: "local", command: ["npx", "-y", "my server"] } } } }])
})

test("disabling a server writes disabled: true and Restart calls disconnect then connect", async () => {
  await using app = await setup({
    focus: "mcp",
    global: { mcp: { servers: { files: { type: "local", command: ["run"], timeout: { startup: 5 } } } } },
    servers: [{ name: "files", status: { status: "connected" }, scope: "global" }],
  })
  await app.until(() => app.line("files").includes("ready"))
  await app.to("files")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("MCP server files"))
  await app.to("Restart")
  app.mockInput.pressEnter()
  await app.until(() => app.calls.length === 2)
  expect(app.calls).toEqual(["disconnect files", "connect files"])
  await app.to("Disabled")
  app.mockInput.pressEnter()
  await app.until(() => app.line("Disabled").includes("yes"))
  await app.to("Save")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("+ Add MCP server"))
  expect(app.patches).toEqual([
    { mcp: { servers: { files: { type: "local", command: ["run"], timeout: { startup: 5 }, disabled: true } } } },
  ])
})

test("environment and headers values render masked and do not match searches", async () => {
  await using app = await setup({
    focus: "mcp",
    global: {
      mcp: {
        servers: {
          files: { type: "local", command: ["run"], environment: { API_KEY: "sekrit-env" } },
          web: { type: "remote", url: "https://x.test", headers: { Authorization: "Bearer sekrit-hdr" } },
        },
      },
    },
  })
  await app.until((f) => f.includes("files") && f.includes("web"))
  await app.to("files")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("MCP server files"))
  expect(app.line("Environment")).toContain("API_KEY=•••")
  expect(app.captureCharFrame()).not.toContain("sekrit")
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("+ Add MCP server"))
  await app.to("web")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("MCP server web"))
  expect(app.line("Headers")).toContain("Authorization=•••")
  expect(app.captureCharFrame()).not.toContain("sekrit")
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("+ Add MCP server"))
  await app.mockInput.typeText("sekrit")
  await app.until((f) => f.includes('No settings match "sekrit"'))
})

test("a project-scoped server shows the override badge and cannot be removed from the page", async () => {
  await using app = await setup({
    focus: "mcp",
    entries: [
      {
        type: "document",
        path: "/p/supercode.json",
        info: { mcp: { servers: { proj: { type: "remote", url: "https://p.test" } } } },
      },
    ],
    servers: [{ name: "proj", status: { status: "failed", error: "boom" }, scope: "project" }],
  })
  await app.until(() => app.line("proj").includes("overridden by project"))
  expect(app.line("proj")).toContain("failed · project")
  await app.to("proj")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("MCP server proj"))
  const frame = app.captureCharFrame()
  expect(frame).toContain("https://p.test")
  expect(frame).toContain("Restart")
  expect(frame).not.toContain("Remove")
  expect(frame).not.toContain("Save")
})
