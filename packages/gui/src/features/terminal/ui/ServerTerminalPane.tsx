import { Terminal } from "@xterm/xterm"
import { useEffect, useRef, useState } from "react"
import type { SupercodeTerminalsApi } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { attachPtyStream, decode } from "../model/ptyStream"
import "@xterm/xterm/css/xterm.css"

export function ServerTerminalPane({
  ptyID,
  api,
  onFocus,
}: {
  ptyID: string
  api: SupercodeTerminalsApi
  onFocus?: () => void
}) {
  const hostRef = useRef<HTMLDivElement>(null)
  const [failure, setFailure] = useState("")

  useEffect(() => {
    const host = hostRef.current
    if (!host) return
    const term = new Terminal({ cursorBlink: true, scrollback: 5000, convertEol: false })
    term.open(host)
    const enc = new TextEncoder()
    const attachmentID = crypto.randomUUID()
    let closed = false
    let stream: ReturnType<typeof attachPtyStream> | undefined

    const connect = async () => {
      const snap = await api.snapshot(ptyID)
      if (closed) return
      term.resize(snap.size.cols, snap.size.rows)
      const cp = decode(snap.checkpoint)
      if (cp) term.write(cp)
      const socket = await api.attach({
        ptyID,
        cursor: snap.tail,
        attachmentID,
        takeover: true,
      })
      if (closed) return socket.close()
      stream = attachPtyStream(socket, attachmentID, () => ({ cols: term.cols, rows: term.rows }), {
        output: (data) => term.write(data),
        resize: (size, checkpoint) => {
          term.resize(size.cols, size.rows)
          if (!checkpoint) return
          term.write(new Uint8Array([0x1b, 0x63, ...checkpoint]))
        },
        ready: () => undefined,
        controller: () => undefined,
        exited: () => term.writeln("\r\n[process exited]"),
        failed: (msg) => {
          if (!closed) setFailure(msg)
        },
      })
    }

    void connect().catch((err) => {
      if (!closed) setFailure(err instanceof Error ? err.message : "Terminal connection failed")
    })
    const data = term.onData((d) => stream?.sendInput(enc.encode(d)))
    return () => {
      closed = true
      data.dispose()
      stream?.close()
      term.dispose()
    }
  }, [ptyID, api])

  return (
    <div className="space-y-1">
      {failure ? (
        <p role="alert" className="text-[12px] text-red-400">
          {failure}
        </p>
      ) : null}
      <div
        ref={hostRef}
        role="group"
        aria-label="Terminal"
        className="overflow-hidden rounded border border-content/10"
        onMouseDown={() => {
          onFocus?.()
        }}
        onFocus={() => onFocus?.()}
      />
    </div>
  )
}
