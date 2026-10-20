export * as LspClient from "./client.js"

import { spawn } from "node:child_process"
import { Option, Schema } from "effect"

export interface Capabilities {
  readonly definition: boolean
  readonly references: boolean
  readonly symbols: boolean
}

export interface Position {
  readonly line: number
  readonly character: number
}

export interface Range {
  readonly start: Position
  readonly end: Position
}

export interface Location {
  readonly uri: string
  readonly range: Range
}

export interface Symbol {
  readonly name: string
  readonly kind: number
  readonly range: Range
  readonly children: readonly Symbol[]
}

export interface Interface {
  readonly capabilities: Capabilities
  readonly sync: (uri: string, languageId: string, text: string) => void
  readonly definition: (uri: string, pos: Position) => Promise<readonly Location[]>
  readonly references: (uri: string, pos: Position) => Promise<readonly Location[]>
  readonly symbols: (uri: string) => Promise<readonly Symbol[]>
  readonly close: () => Promise<void>
}

export interface Opts {
  readonly command: readonly string[]
  readonly cwd: string
  readonly env?: Record<string, string>
  readonly initialization?: Record<string, unknown>
  readonly timeoutMs?: number
}

type Json = Record<string, unknown>
type Pending = { resolve: (val: unknown) => void; reject: (err: Error) => void }

const decodeJson = Schema.decodeUnknownOption(Schema.fromJsonString(Schema.Unknown))

const isObj = (val: unknown): val is Json => typeof val === "object" && val !== null

export const connect = async (opts: Opts): Promise<Interface> => {
  const timeout = opts.timeoutMs ?? 10_000
  const proc = spawn(opts.command[0], opts.command.slice(1), {
    cwd: opts.cwd,
    env: { ...process.env, ...opts.env },
    stdio: ["pipe", "pipe", "ignore"],
  })
  const pending = new Map<number, Pending>()
  const versions = new Map<string, { version: number; text: string }>()
  let seq = 0
  let buf = Buffer.alloc(0)
  let dead: Error | undefined

  const fail = (err: Error) => {
    dead = dead ?? err
    pending.forEach((p) => p.reject(dead!))
    pending.clear()
  }

  const write = (msg: Json) => {
    const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", ...msg }))
    proc.stdin.write(Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]))
  }

  const handle = (msg: Json) => {
    if (typeof msg.id === "number" && !("method" in msg)) {
      const p = pending.get(msg.id)
      if (!p) return
      pending.delete(msg.id)
      if (isObj(msg.error)) return p.reject(new Error(String(msg.error.message)))
      return p.resolve(msg.result)
    }
    if ("method" in msg && msg.id !== undefined) write({ id: msg.id, result: null })
  }

  const drain = () => {
    const end = buf.indexOf("\r\n\r\n")
    if (end === -1) return
    const len = Number(/Content-Length:\s*(\d+)/i.exec(buf.subarray(0, end).toString())?.[1])
    if (!Number.isFinite(len)) return fail(new Error("Malformed LSP frame"))
    if (buf.length < end + 4 + len) return
    const msg = decodeJson(buf.subarray(end + 4, end + 4 + len).toString())
    buf = buf.subarray(end + 4 + len)
    if (Option.isNone(msg)) {
      proc.kill()
      return fail(new Error("Malformed LSP frame"))
    }
    if (isObj(msg.value)) handle(msg.value)
    drain()
  }

  proc.stdout.on("data", (chunk: Buffer) => {
    buf = Buffer.concat([buf, chunk])
    drain()
  })
  proc.on("error", (err) => fail(err))
  proc.on("exit", (code) => fail(new Error(`Language server exited (${code})`)))
  proc.stdin.on("error", (err) => fail(err))

  const request = (method: string, params: unknown) =>
    new Promise<unknown>((resolve, reject) => {
      if (dead) return reject(dead)
      seq += 1
      const id = seq
      const timer = setTimeout(() => {
        pending.delete(id)
        reject(new Error(`LSP ${method} timed out`))
      }, timeout)
      pending.set(id, {
        resolve: (val) => (clearTimeout(timer), resolve(val)),
        reject: (err) => (clearTimeout(timer), reject(err)),
      })
      write({ id, method, params })
    })

  const init = await request("initialize", {
    processId: process.pid,
    rootUri: `file://${opts.cwd}`,
    capabilities: { textDocument: { documentSymbol: { hierarchicalDocumentSymbolSupport: true } } },
    initializationOptions: opts.initialization,
  }).catch(async (err: Error) => {
    proc.kill()
    throw err
  })
  write({ method: "initialized", params: {} })

  const caps = isObj(init) && isObj(init.capabilities) ? init.capabilities : {}
  const capabilities: Capabilities = {
    definition: Boolean(caps.definitionProvider),
    references: Boolean(caps.referencesProvider),
    symbols: Boolean(caps.documentSymbolProvider),
  }

  const locations = (val: unknown): Location[] =>
    (Array.isArray(val) ? val : val ? [val] : []).flatMap((item: unknown) => {
      if (!isObj(item)) return []
      const uri = item.uri ?? item.targetUri
      const range = item.range ?? item.targetSelectionRange
      return typeof uri === "string" && isObj(range) ? [{ uri, range: range as unknown as Range }] : []
    })

  const symbol = (item: Json): Symbol => ({
    name: String(item.name),
    kind: Number(item.kind),
    range: (item.selectionRange ?? item.range ?? (item.location as Json | undefined)?.range) as Range,
    children: Array.isArray(item.children) ? item.children.filter(isObj).map(symbol) : [],
  })

  return {
    capabilities,
    sync: (uri, languageId, text) => {
      const prev = versions.get(uri)
      if (prev?.text === text) return
      const version = (prev?.version ?? 0) + 1
      versions.set(uri, { version, text })
      if (!prev)
        return write({ method: "textDocument/didOpen", params: { textDocument: { uri, languageId, version, text } } })
      write({
        method: "textDocument/didChange",
        params: { textDocument: { uri, version }, contentChanges: [{ text }] },
      })
    },
    definition: async (uri, position) =>
      locations(await request("textDocument/definition", { textDocument: { uri }, position })),
    references: async (uri, position) =>
      locations(
        await request("textDocument/references", {
          textDocument: { uri },
          position,
          context: { includeDeclaration: true },
        }),
      ),
    symbols: async (uri) => {
      const res = await request("textDocument/documentSymbol", { textDocument: { uri } })
      return Array.isArray(res) ? res.filter(isObj).map(symbol) : []
    },
    close: async () => {
      if (dead) return
      await request("shutdown", null).catch(() => undefined)
      write({ method: "exit" })
      proc.kill()
    },
  }
}
