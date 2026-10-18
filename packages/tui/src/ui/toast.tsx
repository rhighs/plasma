import { createContext, createSignal, onCleanup, useContext, type ParentProps, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { useTheme } from "../context/theme"
import { useRenderer } from "@opentui/solid"
import { errorMessage } from "../util/error"
export type ToastOptions = {
  title?: string
  message: string
  variant: "info" | "success" | "warning" | "error"
  duration: number
  action?: {
    label: string
    run: () => void
  }
}
type ToastInput = Omit<ToastOptions, "duration"> & { duration?: number }

const GLYPH: Record<ToastOptions["variant"], string> = {
  info: "·",
  success: "✓",
  warning: "!",
  error: "×",
}

function ToastSurface(props: {
  toast: ToastOptions
  pending?: number
  onHover?: (hovered: boolean) => void
  onActivate: () => void
}) {
  const theme = useTheme()
  const renderer = useRenderer()
  const [hovered, setHovered] = createSignal(false)
  const hover = (value: boolean) => {
    setHovered(value)
    props.onHover?.(value)
  }
  const glyph = () => (props.toast.variant === "error" ? theme.text.feedback.error.base : theme.text.muted)
  return (
    <box
      height={1}
      flexShrink={0}
      paddingLeft={2}
      paddingRight={2}
      onMouseOver={() => hover(true)}
      onMouseOut={() => hover(false)}
      onMouseUp={() => {
        if (renderer.getSelection()?.getSelectedText()) return
        props.onActivate()
      }}
    >
      <text fg={theme.text.muted} wrapMode="none" truncate>
        <span style={{ fg: glyph() }}>{GLYPH[props.toast.variant] + " "}</span>
        <Show when={props.toast.title}>{props.toast.title} · </Show>
        {props.toast.message}
        <Show when={props.pending}>{` · +${props.pending} more`}</Show>
        <Show when={props.toast.action}>
          {(action) => (
            <span style={{ fg: hovered() ? theme.text.base : theme.text.muted }}>{` · ${action().label}`}</span>
          )}
        </Show>
      </text>
    </box>
  )
}

export function Toast() {
  const toast = useToast()

  return (
    <Show when={toast.currentToast}>
      {(current) => (
        <ToastSurface
          toast={current()}
          pending={toast.pending}
          onHover={(hovered) => (hovered ? toast.pause() : toast.resume())}
          onActivate={toast.activate}
        />
      )}
    </Show>
  )
}

function init() {
  const [store, setStore] = createStore({
    currentToast: null as ToastOptions | null,
    queue: [] as ToastOptions[],
  })

  let timeoutHandle: NodeJS.Timeout | null = null
  let startedAt = 0
  let remaining = 0
  let paused = false

  const clear = () => {
    if (!timeoutHandle) return
    clearTimeout(timeoutHandle)
    timeoutHandle = null
  }

  const start = (duration: number) => {
    clear()
    remaining = duration
    startedAt = Date.now()
    timeoutHandle = setTimeout(() => dismiss(), duration).unref()
  }

  const dismiss = () => {
    clear()
    const next = store.queue[0]
    setStore("queue", (queue) => queue.slice(1))
    setStore("currentToast", next ?? null)
    if (!next) {
      paused = false
      return
    }
    remaining = next.duration
    if (!paused) start(next.duration)
  }

  const toast = {
    /** Passing no options shows nothing, so callers whose outcome is usually silent can pass
     * the result of a lookup that may have nothing to say. */
    show(options?: ToastInput) {
      if (!options) return
      const toastOptions = { ...options, duration: options.duration ?? 5000 }
      if (store.currentToast && (paused || store.queue.length > 0)) {
        setStore("queue", (queue) => [...queue, toastOptions])
        return
      }
      setStore("currentToast", toastOptions)
      start(toastOptions.duration)
    },
    error: (err: unknown) => {
      toast.show({ variant: "error", message: errorMessage(err) })
    },
    pause() {
      if (!store.currentToast || paused) return
      paused = true
      remaining = Math.max(0, remaining - (Date.now() - startedAt))
      clear()
    },
    resume() {
      if (!store.currentToast || !paused) return
      paused = false
      start(remaining)
    },
    dismiss,
    activate() {
      const action = store.currentToast?.action
      dismiss()
      action?.run()
    },
    get currentToast(): ToastOptions | null {
      return store.currentToast
    },
    get pending() {
      return store.queue.length
    },
  }
  onCleanup(clear)
  return toast
}

export type ToastContext = ReturnType<typeof init>

const ctx = createContext<ToastContext>()

export function ToastProvider(props: ParentProps) {
  const value = init()
  return <ctx.Provider value={value}>{props.children}</ctx.Provider>
}

export function useToast() {
  const value = useContext(ctx)
  if (!value) {
    throw new Error("useToast must be used within a ToastProvider")
  }
  return value
}
