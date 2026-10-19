import { describe, expect, it } from "vitest"
import { attachPtyStream, decode, interactionFrame, type PtySocket, type PtyStreamHandlers } from "./ptyStream"

class FakeSocket implements PtySocket {
  readyState = 1
  sent: Uint8Array[] = []
  closed = false
  private fns: Record<string, ((event: { data: unknown }) => void)[]> = {}
  send(data: Uint8Array) {
    this.sent.push(data)
  }
  close() {
    this.closed = true
  }
  addEventListener(type: string, fn: (event: { data: unknown }) => void) {
    ;(this.fns[type] ??= []).push(fn)
  }
  emit(type: string, data?: unknown) {
    this.fns[type]?.forEach((fn) => fn({ data }))
  }
  json(msg: object) {
    this.emit("message", JSON.stringify(msg))
  }
}

function setup() {
  const socket = new FakeSocket()
  const log = {
    output: [] as string[],
    resize: [] as unknown[],
    ready: 0,
    controller: [] as boolean[],
    exited: 0,
    failed: [] as string[],
  }
  const h: PtyStreamHandlers = {
    output: (d) => log.output.push(new TextDecoder().decode(d)),
    resize: (s, c) => log.resize.push([s, c && new TextDecoder().decode(c)]),
    ready: () => log.ready++,
    controller: (on) => log.controller.push(on),
    exited: () => log.exited++,
    failed: (m) => log.failed.push(m),
  }
  const stream = attachPtyStream(socket, "me", () => ({ cols: 100, rows: 30 }), h)
  return { socket, log, stream }
}

const attached = { type: "attached", inputProtocol: 1, role: "controller", info: { size: { cols: 100, rows: 30 } } }

describe("persistent pty stream", () => {
  it("frames interaction and input with the viewport size", () => {
    expect([...interactionFrame({ cols: 258, rows: 3 })]).toEqual([0, 1, 2, 0, 3])
    expect([...interactionFrame({ cols: 1, rows: 2 }, new Uint8Array([65]))]).toEqual([1, 0, 1, 0, 2, 65])
  })

  it("queues input until replay completes, then flushes it as framed input", () => {
    const { socket, stream, log } = setup()
    socket.json(attached)
    stream.sendInput(new Uint8Array([108, 115]))
    expect(socket.sent).toEqual([])
    socket.json({ type: "replay_complete" })
    expect(log.ready).toBe(1)
    expect(socket.sent.map((f) => [...f])).toEqual([[1, 0, 100, 0, 30, 108, 115]])
    stream.sendInput(new Uint8Array([10]))
    expect([...socket.sent[1]!]).toEqual([1, 0, 100, 0, 30, 10])
  })

  it("delivers output and resize checkpoints in order", () => {
    const { socket, log } = setup()
    socket.json(attached)
    socket.emit("message", new TextEncoder().encode("hi").buffer)
    socket.json({ type: "resized", cols: 80, rows: 24, checkpoint: btoa("snap") })
    expect(log.output).toEqual(["hi"])
    expect(log.resize).toEqual([
      [{ cols: 100, rows: 30 }, undefined],
      [{ cols: 80, rows: 24 }, "snap"],
    ])
  })

  it("takes control on a controller change to this attachment and ignores others", () => {
    const { socket, log } = setup()
    socket.json({ ...attached, role: "viewer" })
    socket.json({ type: "replay_complete" })
    expect(socket.sent).toEqual([])
    socket.json({ type: "controller_changed", attachmentID: "someone-else" })
    expect(socket.sent).toEqual([])
    socket.json({ type: "controller_changed", attachmentID: "me" })
    expect(socket.sent.map((f) => [...f])).toEqual([[0, 0, 100, 0, 30]])
    expect(log.controller).toEqual([false, false, true])
  })

  it("rejects a server without the input protocol", () => {
    const { socket, log } = setup()
    socket.json({ type: "attached", inputProtocol: 0 })
    expect(log.failed).toEqual(["Persistent terminal server is out of date; restart Supercode"])
    expect(socket.closed).toBe(true)
  })

  it("reports a disconnect unless the process exited or the pane closed it", () => {
    const a = setup()
    a.socket.emit("close")
    expect(a.log.failed).toEqual(["Terminal disconnected"])
    const b = setup()
    b.socket.json({ type: "exited" })
    b.socket.emit("close")
    expect(b.log.exited).toBe(1)
    expect(b.log.failed).toEqual([])
    const c = setup()
    c.stream.close()
    c.socket.emit("close")
    c.socket.emit("error")
    expect(c.log.failed).toEqual([])
    expect(c.socket.closed).toBe(true)
  })

  it("never writes while the socket is not open", () => {
    const { socket, stream } = setup()
    socket.json(attached)
    socket.json({ type: "replay_complete" })
    socket.sent.length = 0
    socket.readyState = 3
    stream.sendInput(new Uint8Array([1]))
    expect(socket.sent).toEqual([])
  })

  it("decodes base64 checkpoints", () => {
    expect(decode(undefined)).toBeUndefined()
    expect([...decode(btoa("ab"))!]).toEqual([97, 98])
  })
})
