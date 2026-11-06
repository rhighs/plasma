import { afterEach, describe, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { type BrowserChannel, type ChannelOptions, createBrowserChannel } from "../src/channel.ts"
import { readOwnerRecord } from "../src/discovery.ts"

const ORIGIN = "chrome-extension://testextensionid"

type Message = Record<string, unknown>

const isMessage = (value: unknown): value is Message => value !== null && typeof value === "object"

const dirs: string[] = []
const channels: BrowserChannel[] = []
const sockets: WebSocket[] = []

const tempFile = async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "scb-channel-"))
  dirs.push(dir)
  return path.join(dir, "bridge.json")
}

const freePort = async () => {
  const probe = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: () => new Response("probe") })
  const port = probe.port
  await probe.stop(true)
  if (port === undefined) throw new Error("probe did not bind")
  return port
}

const channel = async (options: Partial<ChannelOptions> & { port: number; stateFile: string }) => {
  const created = await createBrowserChannel({
    extensionOrigin: ORIGIN,
    resolveMs: 1_500,
    ...options,
  })
  channels.push(created)
  return created
}

const nextMessage = (socket: WebSocket, predicate: (message: Message) => boolean) =>
  new Promise<Message>((resolve) => {
    const listener = (event: MessageEvent) => {
      let parsed: Message
      try {
        const value: unknown = JSON.parse(String(event.data))
        if (!isMessage(value)) return
        parsed = value
      } catch {
        return
      }
      if (!predicate(parsed)) return
      socket.removeEventListener("message", listener)
      resolve(parsed)
    }
    socket.addEventListener("message", listener)
  })

const connectExtension = async (port: number, token: string) => {
  const socket = new WebSocket(`ws://127.0.0.1:${port}/ws`, { headers: { origin: ORIGIN } })
  sockets.push(socket)
  await new Promise<void>((resolve, reject) => {
    socket.addEventListener("open", () => resolve(), { once: true })
    socket.addEventListener("error", () => reject(new Error("socket error")), { once: true })
  })
  const welcome = nextMessage(socket, (message) => message.t === "auth-ok")
  socket.send(JSON.stringify({ t: "auth", token }))
  await welcome
  return socket
}

afterEach(async () => {
  for (const socket of sockets.splice(0)) {
    try {
      socket.close()
    } catch {
      // Socket cleanup can race with the close event.
    }
  }
  for (const created of channels.splice(0)) await created.stop()
  for (const dir of dirs.splice(0)) await rm(dir, { recursive: true, force: true })
})

describe("channel", () => {
  test("the first channel owns the bridge and records itself", async () => {
    const file = await tempFile()
    const port = await freePort()
    const owner = await channel({ port, stateFile: file, readExtensionToken: async () => "t" })
    expect(owner.mode).toBe("owner")

    const record = await readOwnerRecord(file)
    expect(record?.port).toBe(port)
    expect(record?.pid).toBe(process.pid)

    const status = await owner.status()
    expect(status.mode).toBe("owner")
    expect(status.connected).toBe(false)
    expect(status.paired).toBe(true)
  })

  test("a second channel forwards to the owner", async () => {
    const file = await tempFile()
    const port = await freePort()
    const owner = await channel({ port, stateFile: file, readExtensionToken: async () => "t" })
    expect(owner.mode).toBe("owner")
    const socket = await connectExtension(port, "t")

    const proxy = await channel({ port, stateFile: file, readExtensionToken: async () => "t" })
    expect(proxy.mode).toBe("proxy")

    const status = await proxy.status()
    expect(status.mode).toBe("proxy")
    expect(status.owner?.pid).toBe(process.pid)
    expect(status.connected).toBe(true)
    expect(status.paired).toBe(true)

    const reply = nextMessage(socket, (message) => message.t === "req")
    const pending = proxy.request("tabs.list")
    const request = await reply
    socket.send(JSON.stringify({ t: "res", id: request.id, ok: true, result: [{ id: 5 }] }))
    expect(await pending).toEqual([{ id: 5 }])
  })

  test("a proxy takes over when the owner goes away", async () => {
    const file = await tempFile()
    const port = await freePort()
    const owner = await channel({ port, stateFile: file, readExtensionToken: async () => "t" })
    const proxy = await channel({ port, stateFile: file, readExtensionToken: async () => "t" })
    expect(proxy.mode).toBe("proxy")

    await owner.stop()
    expect(await readOwnerRecord(file)).toBeUndefined()

    await expect(proxy.request("tabs.list")).rejects.toThrow("extension not connected")
    expect(proxy.mode).toBe("owner")
    expect(await readOwnerRecord(file)).toBeDefined()

    const status = await proxy.status()
    expect(status.mode).toBe("owner")
  })

  test("reports the bind error when a foreign process holds the port", async () => {
    const file = await tempFile()
    const blocker = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: () => new Response("busy") })
    const port = blocker.port
    if (port === undefined) throw new Error("blocker did not bind")
    try {
      const held = await channel({ port, stateFile: file, resolveMs: 600 })
      expect(held.mode).toBe("unavailable")
      const status = await held.status()
      expect(status.mode).toBe("unavailable")
      expect(status.error).toContain("cannot listen on 127.0.0.1:")
    } finally {
      await blocker.stop(true)
    }
  })
})
