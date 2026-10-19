import { useEffect, useRef, useState, useSyncExternalStore } from "react"
import type { CodeViewDeps, CodeViewState } from "./codeView"
import { codeIntelTransport } from "./codeIntelTransport"
import { startCodeViewSession } from "./codeViewSession"

type Controller = ReturnType<typeof startCodeViewSession>

type Deps = Omit<CodeViewDeps, "ack" | "delayMs">

const idle: CodeViewState = { follow: true, pinned: false, canRestore: false }

export function useCodeView(directory: string | undefined, deps: Deps) {
  const ref = useRef(deps)
  ref.current = deps
  const [controller, setController] = useState<Controller | null>(null)

  useEffect(() => {
    if (!directory) return
    const abort = new AbortController()
    const next = startCodeViewSession({
      transport: codeIntelTransport(),
      directory,
      signal: abort.signal,
      deps: {
        readRevision: (path) => ref.current.readRevision(path),
        isDirty: (path) => ref.current.isDirty(path),
        isTyping: () => ref.current.isTyping(),
        layout: () => ref.current.layout(),
        open: (op, focus) => ref.current.open(op, focus),
        activate: (path) => ref.current.activate(path),
        close: (paths) => ref.current.close(paths),
      },
    })
    setController(next)
    return () => {
      abort.abort()
      setController(null)
    }
  }, [directory])

  return { state: useCodeViewState(controller), controller }
}

export function useCodeViewState(controller: Pick<Controller, "subscribe" | "getState"> | null): CodeViewState {
  return useSyncExternalStore(
    (fn) => controller?.subscribe(fn) ?? (() => {}),
    () => controller?.getState() ?? idle,
  )
}
