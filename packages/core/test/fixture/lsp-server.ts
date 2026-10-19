const versions = new Map<string, number>()
let buf = Buffer.alloc(0)
const mode = process.argv[2]

const send = (msg: object) => {
  const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", ...msg }))
  process.stdout.write(Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]))
}

type Msg = { id?: number; method?: string; params?: { textDocument: { uri: string; version: number } } }

const handle = (msg: Msg) => {
  if (msg.method === "initialize" && mode === "garbage") {
    const bad = Buffer.from("{not json")
    return void process.stdout.write(Buffer.concat([Buffer.from(`Content-Length: ${bad.length}\r\n\r\n`), bad]))
  }
  if (msg.method === "initialize")
    return send({
      id: msg.id,
      result: {
        capabilities:
          mode === "defs-only"
            ? { definitionProvider: true }
            : { definitionProvider: true, referencesProvider: true, documentSymbolProvider: true },
      },
    })
  if (msg.method === "textDocument/didOpen")
    return void versions.set(msg.params.textDocument.uri, msg.params.textDocument.version)
  if (msg.method === "textDocument/didChange")
    return void versions.set(msg.params.textDocument.uri, msg.params.textDocument.version)
  if (msg.method === "shutdown") return send({ id: msg.id, result: null })
  if (msg.method === "exit") return process.exit(0)
  if (msg.id === undefined) return
  const uri = msg.params?.textDocument?.uri
  const version = versions.get(uri) ?? 0
  if (msg.method === "textDocument/definition")
    return send({
      id: msg.id,
      result: [{ uri, range: { start: { line: 0, character: 6 }, end: { line: 0, character: 9 } } }],
    })
  if (msg.method === "textDocument/references")
    return send({
      id: msg.id,
      result: [{ uri, range: { start: { line: version, character: 0 }, end: { line: version, character: 1 } } }],
    })
  if (msg.method === "textDocument/documentSymbol")
    return send({
      id: msg.id,
      result: [
        {
          name: "outer",
          kind: 12,
          range: { start: { line: 0, character: 0 }, end: { line: 3, character: 0 } },
          selectionRange: { start: { line: 0, character: 9 }, end: { line: 0, character: 14 } },
          children: [
            {
              name: "inner",
              kind: 13,
              range: { start: { line: 1, character: 0 }, end: { line: 1, character: 10 } },
              selectionRange: { start: { line: 1, character: 6 }, end: { line: 1, character: 11 } },
            },
          ],
        },
      ],
    })
  send({ id: msg.id, error: { code: -32601, message: "unknown" } })
}

process.stdin.on("data", (chunk: Buffer) => {
  buf = Buffer.concat([buf, chunk])
  for (;;) {
    const end = buf.indexOf("\r\n\r\n")
    if (end === -1) return
    const len = Number(/Content-Length:\s*(\d+)/i.exec(buf.subarray(0, end).toString())?.[1])
    if (buf.length < end + 4 + len) return
    const msg = JSON.parse(buf.subarray(end + 4, end + 4 + len).toString())
    buf = buf.subarray(end + 4 + len)
    handle(msg)
  }
})
