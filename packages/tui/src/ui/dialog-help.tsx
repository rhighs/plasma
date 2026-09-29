import { type ScrollBoxRenderable } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, For, onMount } from "solid-js"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogHints, useDialog } from "./dialog"

export type HelpSection = { title: string; rows: readonly (readonly [string, string])[] }

const shortcutIds: readonly (readonly [string, string])[] = [
  ["command.palette.show", "all commands"],
  ["help.show", "this help"],
  ["session.new", "new session"],
  ["session.list", "sessions"],
  ["open.menu", "recent sessions and projects"],
  ["session.background", "move blocking tools to the background"],
  ["session.queued_prompts", "queued prompts"],
  ["session.tab.next", "next session tab"],
  ["prompt.editor", "compose in $EDITOR"],
  ["app.exit", "quit"],
]

export function helpSections(key: (id: string) => string | undefined): HelpSection[] {
  const settings = key("supercode.settings")
  const sections: HelpSection[] = [
    {
      title: "autonomy",
      rows: [
        ["enter", "send a task · the agent acts on its own"],
        [key("session.interrupt") ?? "ctrl+c", "interrupt the running agent"],
      ],
    },
    {
      title: "workflows",
      rows: [
        ["/workflow ultra <task>", "plan, explore, build, verify, review"],
        ["/workflow <name> <task>", "run one from .supercode/workflows"],
        ["/workflow pause · resume · retry · cancel", ""],
      ],
    },
    {
      title: "goals",
      rows: [
        ["/goal <condition>", "keep working until it holds; no argument opens the goal"],
        ["/goal status · accept · pause · resume · done · clear", "check, add criteria, stop, resume, complete, remove"],
      ],
    },
    {
      title: "tasks & agents",
      rows: [
        ["/tasks", "open a background task or teammate"],
        ["subagents · teams", "results return through the mailbox"],
      ],
    },
    {
      title: "context",
      rows: [
        ["@file", "attach a file"],
        ["@agent · @skill", "hand off to an agent or load a skill"],
        ["/btw <question>", "a side question · f forks the answer"],
        ["?/<command>", "show help for one command without running it"],
      ],
    },
    {
      title: "skills",
      rows: [
        ["supercode skills install <src>", "add a skill from a path or repository"],
        ["/skills", "list installed skills"],
      ],
    },
    {
      title: "settings",
      rows: [[settings ? `/settings · ${settings}` : "/settings", "models, providers, theme and keys"]],
    },
    {
      title: "shortcuts",
      rows: shortcutIds.flatMap(([id, desc]) => {
        const val = key(id)
        return val ? [[val, desc] as const] : []
      }),
    },
  ]
  return sections.filter((section) => section.rows.length > 0)
}

export function DialogHelp() {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const shortcuts = Keymap.useShortcuts()
  const dimensions = useTerminalDimensions()
  const sections = createMemo(() => helpSections((id) => shortcuts.get(id)))
  const pad = createMemo(() => Math.max(...sections().flatMap((s) => s.rows.map(([k, d]) => (d ? k.length : 0)))) + 3)
  const lines = createMemo(() => sections().reduce((n, s) => n + s.rows.length + 2, -1))
  // Keep the title, intro, separators, footer and bottom padding inside Dialog's 60% cap.
  const height = createMemo(() => Math.max(3, Math.min(lines(), Math.floor(dimensions().height * 0.6) - 6)))
  let scroll: ScrollBoxRenderable | undefined

  onMount(() => dialog.setSize("large"))

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      { bind: "return", title: "Close help", group: "Dialog", run: () => dialog.clear() },
      { bind: "escape", title: "Close help", group: "Dialog", run: () => dialog.clear() },
      { bind: "down,j", title: "Scroll help down", group: "Dialog", run: () => scroll?.scrollBy(1) },
      { bind: "up,k", title: "Scroll help up", group: "Dialog", run: () => scroll?.scrollBy(-1) },
      { bind: "pagedown", title: "Page help down", group: "Dialog", run: () => scroll?.scrollBy(height()) },
      { bind: "pageup", title: "Page help up", group: "Dialog", run: () => scroll?.scrollBy(-height()) },
    ],
  }))

  return (
    <box paddingLeft={2} paddingRight={2} paddingBottom={1}>
      <text fg={theme.text.muted}>help</text>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <text fg={theme.text.muted}>supercode acts on its own · you watch, steer and interrupt</text>
      <scrollbox
        ref={(val: ScrollBoxRenderable) => (scroll = val)}
        height={height()}
        scrollbarOptions={{ visible: false }}
      >
        <box gap={1}>
          <For each={sections()}>
            {(section) => (
              <box>
                <text fg={theme.text.muted}>
                  {section.title.toLowerCase()}
                </text>
                <For each={section.rows}>
                  {([k, desc]) => (
                    <text wrapMode="none">
                      <span style={{ fg: theme.text.base }}>{"  " + (desc ? k.padEnd(pad()) : k)}</span>
                      <span style={{ fg: theme.text.muted }}>{desc}</span>
                    </text>
                  )}
                </For>
              </box>
            )}
          </For>
        </box>
      </scrollbox>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <DialogHints hints={[["↑↓", "scroll"], ["esc", "close"]]} />
    </box>
  )
}

export function DialogCommandHelp(props: { name: string; title: string; description?: string; shortcut?: string; arguments?: boolean; aliases?: readonly string[] }) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const dimensions = useTerminalDimensions()
  Keymap.createLayer(() => ({ mode: "modal", commands: [{ bind: "return", title: "Close command help", group: "Dialog", run: () => dialog.clear() }] }))
  return (
    <box paddingLeft={2} paddingRight={2} paddingBottom={1}>
      <text fg={theme.text.muted}>{`help · /${props.name}`}</text>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <text fg={theme.text.base}>{props.title}</text>
      <text fg={theme.text.muted} wrapMode="word">{props.description ?? props.title}</text>
      <text fg={theme.text.muted}>{`/${props.name}${props.arguments ? " <arguments>" : ""}`}</text>
      <For each={props.aliases ?? []}>{(alias) => <text fg={theme.text.muted}>{`alias · /${alias}`}</text>}</For>
      {props.shortcut ? <text fg={theme.text.muted}>{`key · ${props.shortcut}`}</text> : null}
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <DialogHints hints={[["esc", "close"]]} />
    </box>
  )
}
