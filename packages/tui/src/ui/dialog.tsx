import { useRenderer, useTerminalDimensions } from "@opentui/solid"
import {
  batch,
  createContext,
  createEffect,
  For,
  on,
  onCleanup,
  Show,
  useContext,
  type JSX,
  type ParentProps,
} from "solid-js"
import { Keymap } from "../context/keymap"
import { ThemeContextProvider, useTheme } from "../context/theme"
import { InputRenderable, Renderable } from "@opentui/core"
import { createStore } from "solid-js/store"
import { sheetGutter } from "./layout"

export type DialogSize = "medium" | "large" | "xlarge"

export function DialogHints(props: { hints: readonly (readonly [string, string])[] }) {
  const theme = useTheme()
  return (
    <text fg={theme.text.muted} wrapMode="none" flexShrink={0}>
      <For each={props.hints}>
        {([key, label], idx) => (
          <>
            {idx() > 0 ? " · " : ""}
            <span style={{ fg: theme.text.base }}>{key}</span> {label}
          </>
        )}
      </For>
    </text>
  )
}

export function DialogFrame(
  props: ParentProps<{
    title: string
    meta?: JSX.Element
    footer?: JSX.Element
    gap?: number
    id?: string
  }>,
) {
  const theme = useTheme().surface("dialog")
  const dimensions = useTerminalDimensions()
  const gutter = () => sheetGutter(dimensions().width)

  return (
    <box id={props.id} flexDirection="column" flexShrink={1} minHeight={0}>
      <box
        paddingLeft={gutter()}
        paddingRight={gutter()}
        flexDirection="row"
        justifyContent="space-between"
        flexShrink={0}
      >
        <text fg={theme.text.muted} wrapMode="none" truncate>
          {props.title.toLowerCase()}
        </text>
        <Show when={props.meta}>{props.meta}</Show>
      </box>
      <text fg={theme.border.base} wrapMode="none" flexShrink={0}>
        {"─".repeat(dimensions().width)}
      </text>
      <box
        paddingLeft={gutter()}
        paddingRight={gutter()}
        gap={props.gap ?? 0}
        flexDirection="column"
        flexShrink={1}
        minHeight={0}
      >
        {props.children}
      </box>
      <Show when={props.footer !== undefined}>
        <text fg={theme.border.base} wrapMode="none" flexShrink={0}>
          {"─".repeat(dimensions().width)}
        </text>
        <box paddingLeft={gutter()} paddingRight={gutter()} paddingBottom={1} flexShrink={0}>
          {props.footer}
        </box>
      </Show>
    </box>
  )
}

export function Dialog(props: ParentProps) {
  const dimensions = useTerminalDimensions()
  return (
    <ThemeContextProvider context="dialog">
      <box width="100%" maxHeight={Math.max(4, Math.floor(dimensions().height * 0.6))} overflow="hidden" flexShrink={0}>
        {props.children}
      </box>
    </ThemeContextProvider>
  )
}

function init(onInterrupt?: () => boolean, scope?: () => string | undefined) {
  const [store, setStore] = createStore({
    stack: [] as {
      element: JSX.Element
      onClose?: () => void
      key?: unknown
      scope?: string
    }[],
    size: "medium" as DialogSize,
  })

  const renderer = useRenderer()
  const keymap = Keymap.use()

  createEffect(() => {
    if (store.stack.length === 0) return
    const popMode = keymap.mode.push("modal")
    onCleanup(popMode)
  })

  let focus: Renderable | null
  function refocus() {
    setTimeout(() => {
      if (store.stack.length > 0) return
      if (!focus) return
      if (focus.isDestroyed) return
      function find(item: Renderable) {
        for (const child of item.getChildren()) {
          if (child === focus) return true
          if (find(child)) return true
        }
        return false
      }
      const found = find(renderer.root)
      if (!found) return
      focus.focus()
    }, 1)
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    enabled: store.stack.length > 0,
    commands: [
      {
        bind: "escape",
        title: "Close dialog",
        group: "Dialog",
        run: () => {
          if (renderer.getSelection()) {
            renderer.clearSelection()
            return
          }
          const current = store.stack.at(-1)
          current?.onClose?.()
          setStore("stack", store.stack.slice(0, -1))
          refocus()
        },
      },
      {
        bind: "ctrl+c",
        title: "Close dialog",
        group: "Dialog",
        run: () => {
          if (onInterrupt?.()) return
          if (renderer.getSelection()) {
            renderer.clearSelection()
            return
          }
          const editor = renderer.currentFocusedEditor
          if (editor?.plainText) {
            if (editor instanceof InputRenderable) editor.value = ""
            else editor.setText("")
            return
          }
          const current = store.stack.at(-1)
          current?.onClose?.()
          setStore("stack", store.stack.slice(0, -1))
          refocus()
        },
      },
    ],
  }))

  return {
    clear() {
      for (const item of store.stack) {
        if (item.onClose) item.onClose()
      }
      batch(() => {
        setStore("size", "medium")
        setStore("stack", [])
      })
      refocus()
    },
    replace(input: any, onClose?: () => void, options?: { key?: unknown; size?: DialogSize }) {
      if (store.stack.length === 0) {
        focus = renderer.currentFocusedRenderable
        focus?.blur()
      }
      for (const item of store.stack) {
        if (item.onClose) item.onClose()
      }
      batch(() => {
        setStore("size", options?.size ?? "medium")
        setStore("stack", [
          {
            element: input,
            onClose,
            key: options?.key,
            scope: scope?.(),
          },
        ])
      })
    },
    get stack() {
      return store.stack
    },
    get size() {
      return store.size
    },
    get key() {
      return store.stack.at(-1)?.key
    },
    setSize(size: "medium" | "large" | "xlarge") {
      setStore("size", size)
    },
  }
}

export type DialogContext = ReturnType<typeof init>

const ctx = createContext<DialogContext>()

export function DialogProvider(props: ParentProps<{ onInterrupt?: () => boolean; scope?: () => string | undefined }>) {
  const value = init(props.onInterrupt, props.scope)
  // A sheet opened in a session must not follow the user into another tab or route.
  createEffect(
    on(
      () => props.scope?.(),
      (next) => {
        if (value.stack.some((item) => item.scope !== undefined && item.scope !== next)) value.clear()
      },
    ),
  )
  return <ctx.Provider value={value}>{props.children}</ctx.Provider>
}

/** A single prompt-position host; never render it inside the transcript scrollbox. */
export function DialogSheet() {
  const dialog = useDialog()
  return (
    <Show when={dialog.stack.length}>
      <Dialog>{dialog.stack.at(-1)!.element}</Dialog>
    </Show>
  )
}

export function useDialog() {
  const value = useContext(ctx)
  if (!value) {
    throw new Error("useDialog must be used within a DialogProvider")
  }
  return value
}
