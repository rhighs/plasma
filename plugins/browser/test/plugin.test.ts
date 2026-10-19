import { afterEach, describe, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { EXTENSION_CAPABILITIES } from "../src/bridge.ts"
import { EXTENSION_ORIGIN } from "../src/config.ts"
import plugin from "../src/plugin.ts"

type Registered = {
  name: string
  execute: (input: unknown, context: unknown) => Promise<{ content?: string; metadata?: Record<string, unknown> }>
}

type Mock = {
  readonly storage: Map<string, unknown>
  readonly tools: Registered[]
  readonly context: unknown
}

function mockContext(): Mock {
  const storage = new Map<string, unknown>()
  const tools: Registered[] = []
  const context = {
    storage: {
      get: async (key: string) => storage.get(key),
      set: async (key: string, value: unknown) => {
        storage.set(key, value)
      },
      remove: async (key: string) => {
        storage.delete(key)
      },
      scan: async () => ({ entries: [] }),
    },
    tool: {
      transform: async (callback: (editor: { add: (tool: Registered) => void }) => void) => {
        callback({ add: (tool) => tools.push(tool) })
        return { dispose: async () => {} }
      },
    },
  }
  return { storage, tools, context }
}

const dirs: string[] = []

afterEach(async () => {
  for (const dir of dirs.splice(0)) await rm(dir, { recursive: true, force: true })
  delete process.env.SUPERCODE_BROWSER_PORT
  delete process.env.SUPERCODE_BROWSER_STATE_FILE
})

describe("plugin", () => {
  test("registers the browser tool and serves status/pair", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "scb-plugin-"))
    dirs.push(dir)
    process.env.SUPERCODE_BROWSER_PORT = "0"
    process.env.SUPERCODE_BROWSER_STATE_FILE = path.join(dir, "bridge.json")
    const mock = mockContext()
    const cleanup = await plugin.setup(mock.context as never)
    try {
      expect(mock.tools).toHaveLength(1)
      const tool = mock.tools.at(0)
      if (!tool) throw new Error("browser tool was not registered")
      expect(tool.name).toBe("browser")

      const status = await tool.execute({ operation: "status" }, {})
      expect(status.content).toContain("listening on 127.0.0.1:")
      expect(status.metadata?.mode).toBe("owner")
      expect(status.metadata?.connected).toBe(false)
      expect(status.metadata?.paired).toBe(false)

      const pair = await tool.execute({ operation: "pair" }, {})
      expect(pair.content).toContain("Pairing code:")
      expect(String(pair.metadata?.code)).toMatch(/^\d{6}$/)

      const snapshot = await tool.execute({ operation: "snapshot" }, {})
      expect(snapshot.content).toContain("not connected")

      const pointer = await tool.execute({ operation: "pointer", ref: "e1" }, {})
      expect(pointer.content).toContain("not connected")
    } finally {
      if (cleanup) await cleanup()
    }
  })

  test.each([
    { name: "omitted capabilities", hello: { t: "hello" }, stale: true },
    { name: "full capabilities", hello: { t: "hello", capabilities: [...EXTENSION_CAPABILITIES] }, stale: false },
  ])("status reports stale=$stale for $name", async ({ hello, stale }) => {
    const dir = await mkdtemp(path.join(tmpdir(), "scb-plugin-"))
    dirs.push(dir)
    process.env.SUPERCODE_BROWSER_PORT = "0"
    process.env.SUPERCODE_BROWSER_STATE_FILE = path.join(dir, "bridge.json")
    const mock = mockContext()
    const cleanup = await plugin.setup(mock.context as never)
    const tool = mock.tools.at(0)
    if (!tool) throw new Error("browser tool was not registered")
    const sock = { ref: undefined as WebSocket | undefined }
    try {
      const first = await tool.execute({ operation: "status" }, {})
      const pair = await tool.execute({ operation: "pair" }, {})
      const ws = new WebSocket(`ws://127.0.0.1:${first.metadata?.port}/ws`, { headers: { origin: EXTENSION_ORIGIN } })
      sock.ref = ws
      const authed = new Promise<void>((resolve, reject) => {
        ws.addEventListener("open", () => ws.send(JSON.stringify({ t: "pair", code: pair.metadata?.code })), {
          once: true,
        })
        ws.addEventListener("message", (ev) => String(ev.data).includes("pair-ok") && resolve())
        ws.addEventListener("error", () => reject(new Error("socket error")), { once: true })
      })
      await authed
      ws.send(JSON.stringify(hello))
      const status = await (async () => {
        for (let i = 0; i < 50; i += 1) {
          const res = await tool.execute({ operation: "status" }, {})
          if (res.metadata?.connected === true && res.metadata?.extension !== undefined) return res
          await Bun.sleep(20)
        }
        throw new Error("extension did not connect")
      })()
      expect(status.metadata?.stale).toBe(stale)
      expect(status.content?.includes("extension is stale")).toBe(stale)
    } finally {
      sock.ref?.close()
      if (cleanup) await cleanup()
    }
  })
})
