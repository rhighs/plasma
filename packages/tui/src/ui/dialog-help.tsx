import { type ScrollBoxRenderable } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, For, onMount } from "solid-js"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { resolveShortcutSurfaces, SHORTCUT_SURFACES, type ShortcutLookup } from "../util/shortcuts"
import { DialogFrame, DialogHints, useDialog } from "./dialog"

export type HelpSection = { title: string; rows: readonly (readonly [string, string])[] }

/** The command metadata the keys section needs; the live keymap supplies it. */
export type HelpCommand = {
  readonly id: string
  readonly title?: string
  readonly group?: string
}

/** Every command the user can reach with the leader key, keyed, grouped and stably ordered. */
export function helpKeys(shortcuts: ShortcutLookup, commands: readonly HelpCommand[]) {
  return commands
    .flatMap((command) => {
      const key = shortcuts.leader(command.id)[0]
      if (!key) return []
      return [{ key, title: command.title ?? command.id, group: command.group ?? "" }]
    })
    .toSorted((a, b) => a.group.localeCompare(b.group) || a.key.localeCompare(b.key))
}

export function helpSections(shortcuts: ShortcutLookup, commands: readonly HelpCommand[]): HelpSection[] {
  const settings = shortcuts.get("supercode.settings")
  const deleteGoal = shortcuts.get("session.goal.delete")
  const keys = helpKeys(shortcuts, commands)
  // The section is named after the leader key the rows actually start with, so a remapped leader
  // does not leave a `ctrl+x` heading over `space t` rows.
  const keysTitle = keys[0]?.key.split(" ")[0] ?? "keys"
  const sections: HelpSection[] = [
    {
      title: "autonomy",
      rows: [["enter", "send a task · the agent acts on its own"]],
    },
    {
      title: "goals",
      rows: [
        ["/goal <condition>", "keep working until it holds"],
        ["/goal status", "show the goal's state"],
        ["/goal clear", "delete the goal"],
        [deleteGoal ?? "ctrl+x shift+g", "delete the goal"],
      ],
    },
    {
      title: "agents",
      rows: [["subagents · teams", "results return through the mailbox"]],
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
        ["/skills", "browse and manage installed skills"],
      ],
    },
    {
      title: "settings",
      rows: [[settings ? `/settings · ${settings}` : "/settings", "models, providers, theme and keys"]],
    },
    {
      title: "shortcuts",
      rows: resolveShortcutSurfaces(SHORTCUT_SURFACES, shortcuts).map(({ key, label }) => [key, label] as const),
    },
    {
      title: keysTitle,
      rows: keys.map(({ key, title }) => [key, title] as const),
    },
  ]
  return sections.filter((section) => section.rows.length > 0)
}

export function DialogHelp() {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const shortcuts = Keymap.useShortcuts()
  const commands = Keymap.useCommands("registered")
  const dimensions = useTerminalDimensions()
  const sections = createMemo(() =>
    helpSections(
      shortcuts,
      commands().flatMap((command) =>
        command.id ? [{ id: command.id, title: command.title, group: command.group }] : [],
      ),
    ),
  )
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
    <DialogFrame
      title="help"
      footer={
        <DialogHints
          hints={[
            ["↑↓", "scroll"],
            ["esc", "close"],
          ]}
        />
      }
    >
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
                <text fg={theme.text.muted}>{section.title.toLowerCase()}</text>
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
    </DialogFrame>
  )
}

export function DialogCommandHelp(props: {
  name: string
  title: string
  description?: string
  shortcut?: string
  arguments?: boolean
  aliases?: readonly string[]
}) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [{ bind: "return", title: "Close command help", group: "Dialog", run: () => dialog.clear() }],
  }))
  return (
    <DialogFrame title={`help · /${props.name}`} footer={<DialogHints hints={[["esc", "close"]]} />}>
      <text fg={theme.text.base}>{props.title}</text>
      <text fg={theme.text.muted} wrapMode="word">
        {props.description ?? props.title}
      </text>
      <text fg={theme.text.muted}>{`/${props.name}${props.arguments ? " <arguments>" : ""}`}</text>
      <For each={props.aliases ?? []}>{(alias) => <text fg={theme.text.muted}>{`alias · /${alias}`}</text>}</For>
      {props.shortcut ? <text fg={theme.text.muted}>{`key · ${props.shortcut}`}</text> : null}
    </DialogFrame>
  )
}
