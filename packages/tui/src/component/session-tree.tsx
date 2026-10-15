import { RGBA } from "@opentui/core"
import { createMemo, For, Show } from "solid-js"
import { useConfig } from "../config"
import { useData } from "../context/data"
import { useSessionTabs } from "../context/session-tabs"
import { useTheme } from "../context/theme"
import { orchestration } from "../context/orchestration"
import { useRoute } from "../context/route"
import { agentTree, treeRows, type AgentTreeRow } from "./progress/agent-tree"
import { clock, GLYPH } from "./progress/format"
import { spinAt, useNow } from "./progress/pulse"
import { watches } from "../context/watch"

/** The left tree: this session, its subagents, its run's phases, and the other open sessions. */
export function SessionTree(props: { sessionID: string; width: number }) {
  const data = useData()
  const theme = useTheme()
  const route = useRoute()
  const tabs = useSessionTabs()
  const animate = () => useConfig().data.animations ?? true
  const now = useNow(() => true, 1000)
  const session = createMemo(() => data.session.get(props.sessionID))
  const root = createMemo(() => data.session.root(props.sessionID))
  const agents = createMemo(() =>
    treeRows(
      agentTree(orchestration.tasks[root()] ?? [], now(), (task) => {
        const child = task.sessionID ? data.session.get(task.sessionID) : undefined
        const tokens = child ? child.tokens.input + child.tokens.output + child.tokens.reasoning : undefined
        return tokens === undefined ? {} : { tokens }
      }),
      { sessionID: props.sessionID },
    ),
  )
  const run = createMemo(() =>
    orchestration
      .runs[root()]
      ?.find((item) => item.status === "running" || item.status === "paused" || item.status === "queued"),
  )
  const phases = createMemo(() => (run() ? (orchestration.steps[run()!.id] ?? []).filter((step) => step.kind === "phase") : []))
  const others = createMemo(() => tabs.tabs().filter((tab) => tab.sessionID !== root()))
  const watchers = createMemo(() => watches.bySession[root()] ?? [])
  const mark = (status: AgentTreeRow["mark"]) =>
    status === "active" ? spinAt(now(), animate()) : GLYPH[status]
  const tone = (status: AgentTreeRow["mark"]) =>
    status === "active"
      ? theme.text.activity
      : status === "failed"
        ? theme.text.feedback.error.base
        : status === "done"
          ? theme.text.feedback.success.base
          : theme.text.muted
  const open = (sessionID: string | undefined) => {
    if (sessionID) route.navigate({ type: "session", sessionID })
  }
  const meta = (row: AgentTreeRow) => {
    const elapsed = row.elapsed === undefined ? undefined : clock(row.elapsed)
    const tokens = row.tokens === undefined ? undefined : `${Math.round(row.tokens / 1000)}k`
    return [elapsed, tokens].filter(Boolean).join(" · ")
  }

  return (
    <Show when={session()}>
      <box
        width={props.width}
        height="100%"
        flexShrink={0}
        flexDirection="column"
        border={["right"]}
        borderColor={theme.border.base}
        backgroundColor={theme.background.base}
        paddingTop={1}
        paddingLeft={1}
        paddingRight={1}
      >
        <text fg={theme.text.muted} wrapMode="none">
          sessions
        </text>
        <box onMouseUp={() => open(root())}>
          <text fg={theme.text.base} wrapMode="none" truncate>
            › {session()!.title ?? "Untitled session"}
          </text>
        </box>
        <For each={agents()}>
          {(row) => (
            <box flexDirection="row" gap={1} onMouseUp={() => open(row.sessionID)}>
              <text fg={tone(row.mark)} flexShrink={0}>
                {`  ${row.prefix}`}
                {mark(row.mark)}
              </text>
              <text fg={row.here ? theme.text.base : theme.text.muted} wrapMode="none" truncate>
                {row.name}
              </text>
              <Show when={meta(row)}>
                {(value) => (
                  <text fg={theme.text.muted} wrapMode="none" flexShrink={0}>
                    {value()}
                  </text>
                )}
              </Show>
            </box>
          )}
        </For>

        <Show when={phases().length > 0}>
          <box marginTop={1}>
            <text fg={theme.text.muted} wrapMode="none">
              workflow · {run()!.workflow}
            </text>
          </box>
          <For each={phases()}>
            {(step, index) => (
              <box flexDirection="row" gap={1}>
                <text fg={tone(step.state === "running" ? "active" : step.state === "failed" ? "failed" : step.state === "completed" ? "done" : "pending")} flexShrink={0}>
                  {`  ${step.state === "running" ? spinAt(now(), animate()) : GLYPH[step.state === "failed" ? "failed" : step.state === "completed" ? "done" : "pending"]}`}
                </text>
                <text fg={theme.text.muted} wrapMode="none" truncate>
                  {`${index() + 1} ${step.title}`}
                </text>
              </box>
            )}
          </For>
        </Show>

        <Show when={watchers().length > 0}>
          <box marginTop={1}>
            <text fg={theme.text.muted} wrapMode="none">
              watching
            </text>
          </box>
          <For each={watchers()}>
            {(item) => (
              <text fg={item.state === "paused" ? theme.text.muted : theme.text.activity} wrapMode="none" truncate>
                {`  ${item.state === "paused" ? "paused" : "live"} ${item.command.split("\n")[0]} · ${item.injections}`}
              </text>
            )}
          </For>
        </Show>

        <Show when={others().length > 0}>
          <box marginTop={1}>
            <text fg={theme.text.muted} wrapMode="none">
              other sessions
            </text>
          </box>
          <For each={others()}>
            {(tab) => (
              <box onMouseUp={() => open(tab.sessionID)}>
                <text fg={theme.text.muted} wrapMode="none" truncate>
                  {"  "}
                  {tab.title ?? tab.sessionID}
                </text>
              </box>
            )}
          </For>
        </Show>
      </box>
    </Show>
  )
}
