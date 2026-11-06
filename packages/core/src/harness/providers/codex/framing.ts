/** Headerless JSON-RPC / JSONL frames used by the Codex app-server v2 contract. */
export type Frame =
  | { readonly kind: "notification"; readonly method: string; readonly params: unknown }
  | { readonly kind: "request"; readonly id: JsonRpcID; readonly method: string; readonly params: unknown }
  | { readonly kind: "response"; readonly id: JsonRpcID; readonly result?: unknown; readonly error?: RpcError }

export type JsonRpcID = string | number

export interface RpcError {
  readonly code?: number
  readonly message: string
}

export type DecodedFrame = Frame | { readonly kind: "invalid"; readonly reason: InvalidFrameReason }

export type InvalidFrameReason = "frame-too-large" | "invalid-frame" | "invalid-json"

/** Bounds malformed child output without letting it prevent later JSONL frames from being decoded. */
const MAX_FRAME_CHARS = 1_048_576

export class CodexFrameDecoder {
  #buffer = ""
  #discarding = false

  push(chunk: string): readonly DecodedFrame[] {
    const frames: DecodedFrame[] = []
    const input = this.discard(chunk)
    if (input === undefined) return frames
    this.#buffer += input

    while (true) {
      const newline = this.#buffer.indexOf("\n")
      if (newline < 0) return this.handlePartial(frames)
      const line = this.#buffer.slice(0, newline)
      this.#buffer = this.#buffer.slice(newline + 1)
      if (line.length > MAX_FRAME_CHARS) {
        frames.push({ kind: "invalid", reason: "frame-too-large" })
        continue
      }
      const decoded = decode(line)
      if (decoded) frames.push(decoded)
    }
  }

  finish(): readonly DecodedFrame[] {
    if (this.#discarding) return []
    const decoded = decode(this.#buffer)
    this.#buffer = ""
    return decoded ? [decoded] : []
  }

  private discard(chunk: string) {
    if (!this.#discarding) return chunk
    const newline = chunk.indexOf("\n")
    if (newline < 0) return
    this.#discarding = false
    return chunk.slice(newline + 1)
  }

  private handlePartial(frames: DecodedFrame[]) {
    if (this.#buffer.length <= MAX_FRAME_CHARS) return frames
    this.#buffer = ""
    this.#discarding = true
    frames.push({ kind: "invalid", reason: "frame-too-large" })
    return frames
  }
}

function decode(line: string): DecodedFrame | undefined {
  const source = line.trim()
  if (!source) return
  let value: unknown
  try {
    value = JSON.parse(source)
  } catch {
    return { kind: "invalid", reason: "invalid-json" }
  }
  const record = asRecord(value)
  if (!record) return { kind: "invalid", reason: "invalid-frame" }
  if (record.jsonrpc !== undefined && record.jsonrpc !== "2.0") return { kind: "invalid", reason: "invalid-frame" }
  const method = text(record.method)
  const id = rpcID(record.id)
  if (method && id === undefined) return { kind: "notification", method, params: record.params }
  if (method && id !== undefined) return { kind: "request", id, method, params: record.params }
  if (id === undefined || (record.result === undefined && record.error === undefined)) {
    return { kind: "invalid", reason: "invalid-frame" }
  }
  const error = asRecord(record.error)
  return {
    kind: "response",
    id,
    ...(record.result === undefined ? {} : { result: record.result }),
    ...(error && text(error.message)
      ? {
          error: {
            ...(typeof error.code === "number" ? { code: error.code } : {}),
            message: text(error.message)!,
          },
        }
      : {}),
  }
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return
  return value as Record<string, unknown>
}

function rpcID(value: unknown): JsonRpcID | undefined {
  if (typeof value === "string" || typeof value === "number") return value
}

function text(value: unknown): string | undefined {
  if (typeof value !== "string" || !value) return
  return value
}
