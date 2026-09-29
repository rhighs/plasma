/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { markSelected } from "../fixture/selection"
import type { IntegrationInfo, JsonValue } from "@supercode/client"
import { expect, test } from "bun:test"
import { ConfigProvider, type Info } from "../../src/config"
import { SettingsPage, TABS } from "../../src/component/settings/page"
import { build, prefill } from "../../src/component/settings/providers/schemas"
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

type Json = { [key: string]: JsonValue }
type Probe = { ok: boolean; ms: number; models: { id: string; context?: number }[]; error?: string }

const CHAT = "@supercode/ai/providers/openai-compatible"

function integration(id: string, credentials: string[] = []): IntegrationInfo {
  return {
    id,
    name: id,
    methods: [{ type: "key", label: "Manually enter API Key" }],
    connections: credentials.map((c) => ({ type: "credential", id: c, label: c, method: "key" })),
  }
}

async function setup(opts: { global?: Json; integrations?: IntegrationInfo[]; probe?: Probe; lag?: number } = {}) {
  const tmp = await tmpdir()
  const location = { directory: tmp.path, project: { id: "proj_test", directory: tmp.path, canonical: tmp.path } }
  const global: Json = structuredClone(opts.global ?? {})
  const integrations = [...(opts.integrations ?? [])]
  const log: string[] = []
  const patches: Json[] = []
  const keys: { id: string; key: string }[] = []
  const probes: Json[] = []
  const removed: string[] = []
  let lag = 0
  const api = createApi(
    createFetch(async (url, req) => {
      if (url.pathname === "/api/experimental/config/global") return json(global)
      if (url.pathname === "/api/experimental/config" && req.method === "PATCH") {
        const body = (await req.json()) as Json
        patches.push(body)
        log.push("patch")
        const providers = (global.providers ?? {}) as Json
        for (const [k, v] of Object.entries((body.providers ?? {}) as Json)) {
          if (v === null) {
            delete providers[k]
            const idx = integrations.findIndex((i) => i.id === k)
            if (idx >= 0) integrations.splice(idx, 1)
            continue
          }
          providers[k] = v
          if (!integrations.some((i) => i.id === k)) lag = opts.lag ?? 0
          if (!integrations.some((i) => i.id === k)) integrations.push(integration(k))
        }
        global.providers = providers
        return new Response(null, { status: 204 })
      }
      if (url.pathname === "/api/experimental/provider/probe") {
        probes.push((await req.json()) as Json)
        return json(opts.probe ?? { ok: true, ms: 3, models: [] })
      }
      if (url.pathname === "/api/integration") {
        log.push("list")
        if (lag > 0) {
          lag--
          return json({ location, data: integrations.slice(0, -1) })
        }
        return json({ location, data: integrations })
      }
      const key = url.pathname.match(/^\/api\/integration\/([^/]+)\/connect\/key$/)
      if (key) {
        const body = (await req.json()) as { key: string }
        keys.push({ id: decodeURIComponent(key[1]), key: body.key })
        log.push("key")
        return new Response(null, { status: 204 })
      }
      const cred = url.pathname.match(/^\/api\/credential\/([^/]+)$/)
      if (cred && req.method === "DELETE") {
        removed.push(decodeURIComponent(cred[1]))
        return new Response(null, { status: 204 })
      }
    }).fetch,
  )
  const info: Info = {}
  const service = { get: async () => info, update: async () => info }
  const initial: Route = { type: "settings", focus: undefined, back: { type: "home" } }
  const tabs = TABS.filter((t) => t.id === "providers")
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
                        <SettingsPage tabs={tabs} />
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
    { width: 120, height: 30, kittyKeyboard: true },
  )
  app.renderer.start()
  await app.waitForFrame((f) => f.includes("Add custom provider"))
  await Bun.sleep(10)
  const until = (fn: (frame: string) => boolean) => app.waitForFrame(() => fn(markSelected(app.captureSpans())))
  return {
    ...app,
    global,
    patches,
    keys,
    probes,
    removed,
    log,
    until,
    line: (text: string) =>
      markSelected(app.captureSpans())
        .split("\n")
        .find((l) => l.includes(text)) ?? "",
    async enter(text: string, wait: (frame: string) => boolean) {
      await Bun.sleep(10)
      if (text) await app.mockInput.typeText(text)
      await Bun.sleep(5)
      app.mockInput.pressEnter()
      await until(wait)
    },
    async press(n: number, key: "down" | "up" = "down") {
      for (let i = 0; i < n; i++) {
        app.mockInput.pressArrow(key)
        await app.renderOnce()
      }
    },
    async [Symbol.asyncDispose]() {
      app.renderer.destroy()
      await tmp[Symbol.asyncDispose]()
    },
  }
}

const localai = (extra: Json = {}): Json => ({
  package: CHAT,
  name: "localai",
  settings: { baseURL: "http://localhost:8080/v1", discover: false },
  models: { a: { limit: { context: 32000 } } },
  ...extra,
})

test("F1 and AE3: schema, URL, key, probe, limits and name save the provider, then connect its key", async () => {
  await using app = await setup({
    probe: { ok: true, ms: 3, models: [{ id: "a", context: 32000 }, { id: "b" }] },
    lag: 2,
  })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("OpenAI Chat Completions") && f.includes("vLLM"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Base URL"))
  await app.enter("http://localhost:8080/v1", (f) => f.includes("API key"))
  await app.enter("sk-secret", (f) => f.includes("Continue") && f.includes("[x] b"))
  expect(app.probes).toEqual([{ package: CHAT, baseURL: "http://localhost:8080/v1", key: "sk-secret" }])
  await app.press(3)
  await app.enter("", (f) => f.includes("Context limit for b"))
  await app.enter("64000", (f) => f.includes("Output limit for b"))
  await app.enter("4096", (f) => f.includes("Name"))
  await app.enter("localai", (f) => f.includes("localai") && !f.includes("Step"))
  await app.until(() => app.keys.length === 1)
  expect(app.patches).toEqual([
    {
      providers: {
        localai: {
          package: CHAT,
          name: "localai",
          settings: { baseURL: "http://localhost:8080/v1", discover: false },
          models: { a: { limit: { context: 32000 } }, b: { limit: { context: 64000, output: 4096 } } },
        },
      },
    },
  ])
  expect(JSON.stringify(app.patches)).not.toContain("sk-secret")
  expect(JSON.stringify(app.global)).not.toContain("sk-secret")
  expect(app.keys).toEqual([{ id: "localai", key: "sk-secret" }])
  const between = app.log.slice(app.log.indexOf("patch"), app.log.indexOf("key"))
  expect(between.filter((x) => x === "list").length).toBeGreaterThanOrEqual(3)
  await app.until(() => app.line("localai").includes("http://localhost:8080/v1"))
  expect(app.line("localai")).toContain("2 models")
})

test("AE2: a refused probe shows the error, save anyway adds a typed model and marks the row", async () => {
  await using app = await setup({ probe: { ok: false, ms: 1, models: [], error: "connect ECONNREFUSED" } })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("OpenAI Chat Completions"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Base URL"))
  await app.enter("http://localhost:9/v1", (f) => f.includes("API key"))
  await app.enter("", (f) => f.includes("ECONNREFUSED") && f.includes("save anyway"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Type a model id"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Model id"))
  await app.enter("qwen", (f) => f.includes("Context limit for qwen"))
  await app.enter("32000", (f) => f.includes("Output limit for qwen"))
  await app.enter("", (f) => f.includes("[x] qwen"))
  await app.press(2)
  await app.enter("", (f) => f.includes("Name"))
  await app.enter("Local Box", (f) => !f.includes("Step"))
  expect(app.patches).toEqual([
    {
      providers: {
        "local-box": {
          package: CHAT,
          name: "Local Box",
          settings: { baseURL: "http://localhost:9/v1" },
          models: { qwen: { limit: { context: 32000 } } },
        },
      },
    },
  ])
  expect(app.keys).toEqual([])
  await app.until(() => app.line("Local Box").includes("last test failed"))
})

test("Esc on the first step writes nothing and Esc later goes back one step keeping values", async () => {
  await using app = await setup()
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("OpenAI Chat Completions"))
  app.mockInput.pressArrow("down")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Base URL"))
  await app.enter("http://h:1/v1", (f) => f.includes("API key"))
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("Base URL") && f.includes("http://h:1/v1"))
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("▸ OpenAI Responses"))
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("Add custom provider") && !f.includes("Step"))
  expect(app.patches).toEqual([])
  expect(app.captureCharFrame()).toContain("[Providers]")
})

test("the name step rejects a catalog id and an existing custom id", async () => {
  await using app = await setup({
    global: { providers: { localai: localai() } },
    integrations: [integration("openai"), integration("localai")],
  })
  await app.press(1)
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("OpenAI Chat Completions"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Base URL"))
  await app.enter("http://h:1/v1", (f) => f.includes("API key"))
  await app.enter("", (f) => f.includes("Type a model id"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Model id"))
  await app.enter("m", (f) => f.includes("Context limit for m"))
  await app.enter("1000", (f) => f.includes("Output limit for m"))
  await app.enter("", (f) => f.includes("[x] m"))
  await app.press(2)
  await app.enter("", (f) => f.includes("Name"))
  await app.enter("OpenAI", (f) => f.includes('"openai" is already used'))
  for (const _ of "OpenAI") app.mockInput.pressBackspace()
  await app.enter("localai", (f) => f.includes('"localai" is already used'))
  expect(app.patches).toEqual([])
})

test("editing keeps the id, prefills, keeps headers, capabilities and env refs, and skips connect/key", async () => {
  await using app = await setup({
    global: {
      providers: {
        localai: localai({
          headers: { "x-team": "{env:TOKEN}" },
          models: { a: { limit: { context: 32000 }, capabilities: { tools: true } } },
        }),
      },
    },
    integrations: [integration("localai", ["cred_1"])],
    probe: { ok: true, ms: 1, models: [{ id: "a" }] },
  })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Edit localai") && f.includes("▸ OpenAI Chat Completions"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Base URL") && f.includes("http://localhost:8080/v1"))
  await Bun.sleep(10)
  for (const _ of "/v1") app.mockInput.pressBackspace()
  await app.enter("/v2", (f) => f.includes("API key") && f.includes("keep the stored key"))
  expect(app.captureCharFrame()).not.toContain("cred_1")
  await app.enter("", (f) => f.includes("[x] a"))
  await app.press(2)
  await app.enter("", (f) => f.includes("Name"))
  await app.enter("", (f) => !f.includes("Step"))
  expect(app.patches).toEqual([
    {
      providers: {
        localai: {
          package: CHAT,
          name: "localai",
          settings: { baseURL: "http://localhost:8080/v2", discover: false },
          headers: { "x-team": "{env:TOKEN}" },
          models: { a: { limit: { context: 32000 }, capabilities: { tools: true } } },
        },
      },
    },
  ])
  expect(app.keys).toEqual([])
  expect(app.removed).toEqual([])
})

test("editing a provider with a literal apiKey moves it to the credential store", async () => {
  await using app = await setup({
    global: {
      providers: { localai: localai({ settings: { baseURL: "http://localhost:8080/v1", apiKey: "sk-literal" } }) },
    },
    integrations: [integration("localai")],
  })
  expect(app.captureCharFrame()).not.toContain("sk-literal")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Edit localai"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Base URL"))
  await app.enter("", (f) => f.includes("API key"))
  await app.enter("", (f) => f.includes("[x] a"))
  await app.press(2)
  await app.enter("", (f) => f.includes("Name"))
  await app.enter("", (f) => !f.includes("Step"))
  await app.until(() => app.keys.length === 1)
  expect(JSON.stringify(app.patches)).not.toContain("sk-literal")
  expect(JSON.stringify(app.global)).not.toContain("sk-literal")
  expect(app.keys).toEqual([{ id: "localai", key: "sk-literal" }])
})

test("changing the URL host with the key skipped forces a new key or an explicit clear", async () => {
  await using app = await setup({
    global: { providers: { localai: localai() } },
    integrations: [integration("localai", ["cred_1"])],
  })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Edit localai"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Base URL"))
  await Bun.sleep(10)
  for (const _ of "http://localhost:8080/v1") app.mockInput.pressBackspace()
  await app.enter("https://other.example/v1", (f) => f.includes("API key"))
  await app.enter("", (f) => f.includes("URL host changed"))
  expect(app.probes).toEqual([])
  app.mockInput.pressKey("d", { ctrl: true })
  await app.until((f) => f.includes("[x] a"))
  expect(app.probes.length).toBe(1)
  await app.press(2)
  await app.enter("", (f) => f.includes("Name"))
  await app.enter("", (f) => !f.includes("Step"))
  await app.until(() => app.removed.length === 1)
  expect(app.removed).toEqual(["cred_1"])
  expect(app.keys).toEqual([])
})

test("remove needs two presses, then deletes the entry and its credential", async () => {
  await using app = await setup({
    global: { providers: { localai: localai() } },
    integrations: [integration("localai", ["cred_1"])],
  })
  await app.until(() => app.line("localai").includes("1 model"))
  app.mockInput.pressKey("d", { ctrl: true })
  await app.until((f) => f.includes("again to remove"))
  expect(app.patches).toEqual([])
  app.mockInput.pressKey("d", { ctrl: true })
  await app.until(() => app.removed.length === 1)
  expect(app.patches).toEqual([{ providers: { localai: null } }])
  expect(app.removed).toEqual(["cred_1"])
  await app.until((f) => !f.includes("http://localhost:8080/v1"))
})

test("disable marks every model disabled", async () => {
  await using app = await setup({
    global: { providers: { localai: localai({ models: { a: {}, b: { limit: { context: 1 } } } }) } },
    integrations: [integration("localai", ["cred_1"])],
  })
  await app.until(() => app.line("localai").includes("2 models"))
  app.mockInput.pressKey("t", { ctrl: true })
  await app.until(() => app.line("localai").includes("disabled"))
  expect(app.patches).toEqual([
    {
      providers: {
        localai: localai({ models: { a: { disabled: true }, b: { limit: { context: 1 }, disabled: true } } }),
      },
    },
  ])
})

test("build keeps unrelated fields and only writes discover false for probed picks", () => {
  const raw = localai({ settings: { baseURL: "http://x/v1", timeout: 5 } })
  const draft = prefill("localai", raw)
  expect(draft.url).toBe("http://x/v1")
  const { entry } = build(raw, { ...draft, url: "http://y/v1" })
  expect(entry.settings).toEqual({ baseURL: "http://y/v1", timeout: 5 })
  const probed = build(raw, { ...draft, models: [{ id: "z", on: true, probed: true }] })
  expect(probed.entry.settings).toEqual({ baseURL: "http://x/v1", timeout: 5, discover: false })
  expect(probed.entry.models).toEqual({ z: {} })
})
