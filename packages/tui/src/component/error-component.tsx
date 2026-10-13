import type { ScrollBoxRenderable } from "@opentui/core"
import { useKeyboard, useTerminalDimensions } from "@opentui/solid"
import { createSignal, For, Show } from "solid-js"
import { getScrollAcceleration } from "../util/scroll"
import { useClipboard } from "../context/clipboard"
import { useExit } from "../context/exit"
import { useTuiApp } from "../context/runtime"
import { describeOS, describeTerminal } from "../util/system"

export function ErrorComponent(props: { error: Error; reset: () => void; mode?: "dark" | "light" }) {
  const term = useTerminalDimensions()
  const exit = useExit()
  const clipboard = useClipboard()
  const app = useTuiApp()
  const [copyState, setCopyState] = createSignal<"idle" | "copied" | "unconfirmed" | "failed">("idle")

  // Safe fallback palette per mode (mirrors theme/assets/{darkened,brightened}.json) since the
  // theme context may be the thing that crashed.
  const isLight = props.mode === "light"
  const colors = isLight
    ? {
        bg: "#ffffff",
        element: "#f4f2f8",
        borderSubtle: "#d8d5e0",
        text: "#2f2b3b",
        muted: "#7a7490",
        primary: "#875faf",
        onPrimary: "#ffffff",
        error: "#a3263f",
        success: "#2e7033",
      }
    : {
        bg: "#000000",
        element: "#1a1a1a",
        borderSubtle: "#333333",
        text: "#bec7d1",
        muted: "#6b6890",
        primary: "#875faf",
        onPrimary: "#000000",
        error: "#db6088",
        success: "#9cda7c",
      }

  const message = props.error.message || "An unknown error occurred."
  const stack = props.error.stack || "No stack trace available."
  const report = buildReport(message, stack, app.version)

  const copyReport = () => {
    void clipboard
      .write(report)
      .then((result) => setCopyState(result))
      .catch(() => setCopyState("failed"))
  }

  const actions = [
    {
      key: "c",
      label: () =>
        ({ idle: "copy report", copied: "✓ copied", unconfirmed: "sent (unconfirmed)", failed: "copy failed" })[
          copyState()
        ],
      copy: true,
      onUse: copyReport,
    },
    { key: "r", label: () => "restart", onUse: props.reset },
    { key: "q", label: () => "quit", onUse: () => exit() },
  ]
  const [selected, setSelected] = createSignal(0)
  const move = (delta: number) => setSelected((prev) => (prev + delta + actions.length) % actions.length)
  let scroll: ScrollBoxRenderable | undefined

  useKeyboard((evt) => {
    if (evt.ctrl && evt.name === "c") return exit()
    if (evt.name === "return") {
      evt.preventDefault()
      evt.stopPropagation()
      return actions[selected()].onUse()
    }
    if (evt.name === "left") {
      evt.preventDefault()
      evt.stopPropagation()
      return move(-1)
    }
    if (evt.name === "right") {
      evt.preventDefault()
      evt.stopPropagation()
      return move(1)
    }
    if (evt.name === "tab") {
      evt.preventDefault()
      evt.stopPropagation()
      return move(evt.shift ? -1 : 1)
    }
    // Vertical keys scroll the stack trace; actions navigate horizontally.
    if (evt.name === "up") return scroll?.scrollBy(-1)
    if (evt.name === "down") return scroll?.scrollBy(1)
    if (evt.name === "pageup" && scroll) return scroll.scrollBy(-scroll.height)
    if (evt.name === "pagedown" && scroll) return scroll.scrollBy(scroll.height)
    if (evt.name === "home" && scroll) return scroll.scrollTo(0)
    if (evt.name === "end" && scroll) return scroll.scrollTo(scroll.scrollHeight)
    if (evt.name === "q") return exit()
    if (evt.name === "c") return copyReport()
    if (evt.name === "r") return props.reset()
  })

  const gutter = () => (term().width >= 60 ? 2 : 1)
  const contentWidth = () => Math.min(84, Math.max(1, term().width - gutter() * 2))
  const showFooter = () => term().height >= 20

  return (
    <box
      width={term().width}
      height={term().height}
      backgroundColor={colors.bg}
      flexDirection="column"
      paddingLeft={gutter()}
      paddingRight={gutter()}
    >
      <box width={contentWidth()} flexGrow={1} flexDirection="column" paddingTop={1} paddingBottom={1} gap={1}>
        <text selectable={false} flexShrink={0}>
          <span style={{ fg: colors.primary }}>›</span>
          <span style={{ fg: colors.muted }}> supercode · {app.version}</span>
        </text>

        <box flexDirection="column" flexShrink={0}>
          <text fg={colors.error}>fatal error</text>
          <text fg={colors.text} wrapMode="word">
            {message}
          </text>
        </box>

        <box flexDirection="row" flexWrap="wrap" rowGap={1} flexShrink={0}>
          <For each={actions}>
            {(action, index) => {
              const isSelected = () => selected() === index()
              const copyColor = () =>
                action.copy
                  ? copyState() === "copied"
                    ? colors.success
                    : copyState() === "failed"
                      ? colors.error
                      : undefined
                  : undefined
              return (
                <box flexShrink={0} onMouseDown={() => setSelected(index())} onMouseUp={() => action.onUse()}>
                  <text fg={copyColor() ?? (isSelected() ? colors.primary : colors.muted)}>
                    <Show when={index() > 0}>
                      <span style={{ fg: colors.muted }}> · </span>
                    </Show>
                    {action.key} {action.label()}
                  </text>
                </box>
              )
            }}
          </For>
        </box>

        <box
          flexGrow={1}
          flexBasis={0}
          minHeight={3}
          border={["top"]}
          borderColor={colors.borderSubtle}
          flexDirection="column"
        >
          <box flexDirection="row" justifyContent="space-between" flexShrink={0}>
            <text fg={colors.muted}>details</text>
            <text fg={colors.muted}>↑↓ scroll</text>
          </box>
          <scrollbox
            ref={(element: ScrollBoxRenderable) => (scroll = element)}
            flexGrow={1}
            scrollAcceleration={getScrollAcceleration()}
          >
            <text fg={colors.muted}>{stack}</text>
          </scrollbox>
        </box>

        <Show when={showFooter()}>
          <box flexDirection="column" flexShrink={0}>
            <text fg={colors.muted}>
              {copyState() === "copied"
                ? "Report copied — paste it into a new GitHub issue."
                : copyState() === "unconfirmed"
                  ? "Report sent via OSC 52, but the terminal did not confirm clipboard support."
                  : copyState() === "failed"
                    ? "Clipboard write failed. Try again or report the crash manually."
                    : "Copy the report and open a GitHub issue to help us fix this."}
            </text>
          </box>
        </Show>
      </box>
    </box>
  )
}

function buildReport(message: string, stack: string, version: string) {
  return [
    `TUI crash: ${message}`,
    "",
    `Version: ${version}`,
    `OS: ${describeOS()}`,
    `Terminal: ${describeTerminal()}`,
    "",
    "Stack trace:",
    stack,
  ].join("\n")
}
