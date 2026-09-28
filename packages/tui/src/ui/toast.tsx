import { createContext, createSignal, onCleanup, useContext, type ParentProps, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { useTheme } from "../context/theme"
import { useRenderer, useTerminalDimensions } from "@opentui/solid"
import { TextAttributes } from "@opentui/core"
import { errorMessage } from "../util/error"
import { stringWidth } from "../util/string-width"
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
  info: "◇",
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
  const dimensions = useTerminalDimensions()
  const renderer = useRenderer()
  const [hovered, setHovered] = createSignal(false)
  const hover = (value: boolean) => {
    setHovered(value)
    props.onHover?.(value)
  }
  const max = () => Math.min(64, dimensions().width - 4)
  const tail = () =>
    (props.pending ? String(props.pending).length + 9 : 0) +
    (props.toast.action ? stringWidth(props.toast.action.label) + 4 : 0)
  const head = () => (props.toast.title ? 2 + stringWidth(props.toast.title) : 0)
  const inline = () => 2 + (head() ? head() + 1 : 0) + stringWidth(props.toast.message) + tail() + 2 <= max()
  const width = () =>
    inline()
      ? 2 + (head() ? head() + 1 : 0) + stringWidth(props.toast.message) + tail() + 2
      : Math.min(max(), Math.max(head(), 2 + stringWidth(props.toast.message)) + 2)
  const glyph = () => (props.toast.variant === "error" ? theme.text.feedback.error.base : theme.text.muted)
  const rest = () => (
    <>
      {props.toast.message}
      <Show when={props.pending}>
        <span style={{ fg: theme.text.muted }}>{` · +${props.pending} more`}</span>
      </Show>
      <Show when={inline() && props.toast.action}>
        {(action) => <span style={actionStyle()}>{`  › ${action().label}`}</span>}
      </Show>
    </>
  )
  const actionStyle = () => ({
    fg: hovered() ? theme.hue.accent[200] : theme.text.muted,
    attributes: hovered() ? TextAttributes.BOLD : undefined,
  })

  return (
    <box
      position="absolute"
      top={1}
      right={2}
      width={width()}
      paddingLeft={1}
      paddingRight={1}
      backgroundColor={theme.background.raised.base}
      onMouseOver={() => hover(true)}
      onMouseOut={() => hover(false)}
      onMouseUp={() => {
        if (renderer.getSelection()?.getSelectedText()) return
        props.onActivate()
      }}
    >
      <text fg={theme.text.base} wrapMode="word">
        <span style={{ fg: glyph() }}>{GLYPH[props.toast.variant] + " "}</span>
        <Show when={props.toast.title} fallback={rest()}>
          {props.toast.title}
          <Show when={inline()}>
            <span style={{ fg: theme.text.muted }}>{" · "}</span>
            {rest()}
          </Show>
        </Show>
      </text>
      <Show when={!inline()}>
        <box paddingLeft={2}>
          <Show when={props.toast.title}>
            <text fg={theme.text.base} wrapMode="word">
              {rest()}
            </text>
          </Show>
          <Show when={props.toast.action}>
            {(action) => (
              <text wrapMode="none">
                <span style={actionStyle()}>{`› ${action().label}`}</span>
              </text>
            )}
          </Show>
        </box>
      </Show>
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
    show(options: ToastInput) {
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
