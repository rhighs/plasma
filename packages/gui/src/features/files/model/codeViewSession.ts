import { sameProjectPath } from "../../projects/model/recents"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { createCodeViewController, type CodeViewDeps } from "./codeView"

export type CodeViewSessionOpts = {
  transport: Pick<SupercodeTransport, "watchCodeView" | "codeViewAck">
  directory: string
  deps: Omit<CodeViewDeps, "ack">
  signal: AbortSignal
  retryMs?: number
}

export function startCodeViewSession(opts: CodeViewSessionOpts) {
  const dirs = new Map<string, string>()
  const controller = createCodeViewController({
    ...opts.deps,
    ack: (ack) => {
      const dir = dirs.get(ack.commandID) ?? opts.directory
      dirs.delete(ack.commandID)
      void opts.transport.codeViewAck(dir, ack).catch(() => undefined)
    },
  })
  const watch = async () => {
    while (!opts.signal.aborted) {
      await opts.transport
        .watchCodeView(opts.signal, (cmd) => {
          const dir = cmd.location?.directory
          if (dir && !sameProjectPath(dir, opts.directory)) return
          dirs.set(cmd.data.commandID, dir ?? opts.directory)
          controller.handle(cmd)
        })
        .catch(() => undefined)
      if (opts.signal.aborted) return
      await new Promise((resolve) => setTimeout(resolve, opts.retryMs ?? 5000))
    }
  }
  void watch()
  opts.signal.addEventListener("abort", () => controller.dispose(), { once: true })
  return controller
}
