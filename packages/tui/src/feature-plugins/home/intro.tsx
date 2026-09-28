import { createMemo, createSignal, For, onCleanup, Show } from "solid-js"
import { useTerminalDimensions } from "@opentui/solid"
import { useTheme } from "../../context/theme"
import { Logo, logoWidth } from "../../component/logo"

export const examples: readonly (readonly [string, string])[] = [
  ["/workflow ultra <task>", "plan, build and verify with parallel agents"],
  ["/goal set <criteria>", "keep working until the criteria hold"],
  ["@file", "attach a file as context"],
]

export const tips: readonly string[] = [
  "esc interrupts the agent · type while it runs to steer it",
  "/tasks lists background agents and teammates",
  "/btw asks a side question without derailing the run",
  "/help maps every feature · /settings changes the rest",
  "supercode skills install <source> adds a skill",
  "workflows in .supercode/workflows run with /workflow <name>",
]

export const tipInterval = 12_000

export function homeIntroLayout(width: number, height: number) {
  return { large: width >= logoWidth + 6 && height >= 24, examples: height >= 16, tip: height >= 20 }
}

export function HomeIntro(props: { directory?: string; branch?: string }) {
  const theme = useTheme()
  const dimensions = useTerminalDimensions()
  const layout = createMemo(() => homeIntroLayout(dimensions().width, dimensions().height))
  const [tip, setTip] = createSignal(Math.floor(Date.now() / tipInterval) % tips.length)
  const timer = setInterval(() => setTip((idx) => (idx + 1) % tips.length), tipInterval)
  onCleanup(() => clearInterval(timer))
  const place = createMemo(() => {
    if (!props.directory) return undefined
    return props.branch ? `${props.directory} (${props.branch})` : props.directory
  })
  const pad = createMemo(() => Math.max(...examples.map(([cmd]) => cmd.length)) + 2)

  return (
    <box flexShrink={0} gap={1}>
      <box flexShrink={0}>
        <Show
          when={layout().large}
          fallback={
            <box flexDirection="row">
              <Logo compact />
              <Show when={place()}>
                <text fg={theme.text.muted}> · {place()}</text>
              </Show>
            </box>
          }
        >
          <Logo />
          <Show when={place()}>
            <box paddingLeft={3} paddingTop={1}>
              <text fg={theme.text.muted}>{place()}</text>
            </box>
          </Show>
        </Show>
      </box>
      <Show when={layout().examples}>
        <box flexShrink={0} paddingLeft={layout().large ? 3 : 0}>
          <For each={examples}>
            {([cmd, desc], idx) => (
              <text wrapMode="none">
                <span style={{ fg: theme.text.muted }}>{idx() === 0 ? "try  " : "     "}</span>
                <span style={{ fg: theme.text.base }}>{cmd.padEnd(pad())}</span>
                <span style={{ fg: theme.text.muted }}>{desc}</span>
              </text>
            )}
          </For>
        </box>
      </Show>
      <Show when={layout().tip}>
        <box flexShrink={0} paddingLeft={layout().large ? 3 : 0}>
          <text fg={theme.text.muted} wrapMode="none">
            {`tip  ${tips[tip()]}`}
          </text>
        </box>
      </Show>
    </box>
  )
}
