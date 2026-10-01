import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import type { Plugin } from "@supercode/plugin/tui"
import { useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js"
import { Locale } from "../../util/locale"
import { agentTree, appendUnlistedSessions, treeRows } from "../../component/progress/agent-tree"
import { AgentTreeView } from "../../component/progress/agent-tree-view"
import { clock, count, GLYPH, SEP, type Mark } from "../../component/progress/format"
import { focus, live, stages } from "../../component/progress/pipeline"
import { accent, PipelineGraph, PipelineLine, stageSummary, tone } from "../../component/progress/pipeline-view"
import { pulseAt, useNow } from "../../component/progress/pulse"
import { activity, outcome, outputTokens as tokens, running, target, verb } from "../../component/progress/verb"
import { currentRun, orchestration } from "../../context/orchestration"

type Context = Plugin.Context

export const ROUTE = "workflow"

const UNSETTLED = new Set<WorkflowRun["status"]>(["queued", "running", "waiting", "paused"])

export type ProgressStyle = "tree" | "tabs" | "bar" | "palette"

export function Progress(props: {
  context: Context
  /** Session whose family this roster belongs to; tasks are keyed by it. */
  sessionID: string
  /** Session shown in the transcript right now. */
  current: string
  /** How to present the roster; see `session.agents` in the TUI config. */
  style: ProgressStyle
  focused?: boolean
  animate?: boolean
  onBlur?: () => void
  onOpenRun?: () => void
}) {
  const theme = () => props.context.theme
  const style = () => props.style
  const animate = () => props.animate ?? true
  const dims = useTerminalDimensions()
  const tasks = createMemo(() => orchestration.tasks[props.sessionID] ?? [])
  const run = createMemo(() => currentRun(props.sessionID))
  const children = createMemo(() =>
    props.context.data.session
      .family(props.sessionID)
      .filter((id) => id !== props.sessionID && props.context.data.session.status(id) === "running")
      .map((id) => ({ id, session: props.context.data.session.get(id) })),
  )
  // A running child can reach the roster before its task row, so it counts as live work too.
  const busy = createMemo(
    () =>
      tasks().some((t) => t.status === "running" || t.status === "waiting") ||
      children().length > 0 ||
      (run() !== undefined && live(run()!)),
  )
  const ticking = createMemo(() => animate() && (tasks().length > 0 || children().length > 0 || run() !== undefined))
  const now = useNow(ticking)
  const pulse = () => pulseAt(now(), animate() && busy())
  const list = createMemo(() => {
    const item = run()
    if (!item || !UNSETTLED.has(item.status)) return []
    return stages(item, orchestration.steps[item.id] ?? [], tasks())
  })
  const [selected, setSelected] = createSignal("")
  const [cursor, setCursor] = createSignal(0)
  const [width, setWidth] = createSignal(dims().width)
  const selectedIndex = () =>
    Math.max(
      0,
      children().findIndex((child) => child.id === selected()),
    )
  const capacity = () => (width() < 60 ? 1 : width() < 100 ? 2 : 3)
  const first = () => Math.max(0, Math.min(selectedIndex(), children().length - capacity()))
  const shown = () => children().slice(first(), first() + capacity())
  const cellWidth = () => Math.max(8, Math.floor((width() - 23) / Math.max(1, shown().length)))
  const tree = createMemo(() => {
    const built = agentTree(
      tasks(),
      now(),
      (task) => {
        const id = task.sessionID
        if (!id) return {}
        const messages = props.context.data.session.message.list(id)
        return {
          activity: activity(messages, (value) => props.context.ui.format.path(value)),
          tokens: tokens(messages),
        }
      },
      { nested: true },
    )
    return {
      ...built,
      rows: appendUnlistedSessions(
        built.rows,
        children().map((child) => ({
          id: child.id,
          parentID: child.session?.parentID,
          agent: child.session?.agent,
          title: child.session?.title,
        })),
        { nested: true },
      ),
    }
  })
  const rows = createMemo(() =>
    treeRows(tree(), {
      sessionID: props.current,
      // The cursor marker only exists while the roster has focus.
      selected: props.focused ? cursor() : -1,
    }),
  )
  const at = () => Math.max(0, Math.min(rows().length - 1, cursor()))
  const open = (id: string | undefined) => {
    if (!id) return
    props.onBlur?.()
    props.context.ui.router.navigate({ type: "session", sessionID: id })
  }
  createEffect(() => {
    const list = children()
    if (list.length === 0) {
      setSelected("")
      if (props.focused && style() !== "tree") props.onBlur?.()
      return
    }
    if (!list.some((child) => child.id === selected())) setSelected(list[0]!.id)
  })
  // Live activity for running rows needs their transcripts; fetch each once while it runs.
  const synced = new Set<string>()
  createEffect(() => {
    if (style() !== "tree") return
    for (const row of tree().rows) {
      if (row.mark !== "active" || !row.sessionID || synced.has(row.sessionID)) continue
      synced.add(row.sessionID)
      void props.context.data.session.message.sync(row.sessionID).catch(() => {})
    }
  })
  createEffect(() => {
    if (rows().length === 0) {
      setCursor(0)
      if (props.focused && style() === "tree") props.onBlur?.()
    }
  })
  // Focusing the roster starts on the first row that is not the session on screen, so Enter
  // opens something instead of re-opening where the user already is.
  createEffect(
    on(
      () => props.focused,
      (focused) => {
        if (!focused || style() !== "tree") return
        const index = rows().findIndex((row) => !row.here)
        setCursor(index < 0 ? 0 : index)
      },
    ),
  )
  props.context.keymap.layer(() => ({
    enabled: () =>
      Boolean(props.focused) &&
      style() !== "palette" &&
      (style() === "tree" ? rows().length > 0 : children().length > 0),
    priority: 20,
    commands:
      style() === "tree"
        ? [
            { bind: "up", title: "Previous agent", group: "Agents", run: () => setCursor(Math.max(0, at() - 1)) },
            {
              bind: "down",
              title: "Next agent",
              group: "Agents",
              run: () => setCursor(Math.min(rows().length - 1, at() + 1)),
            },
            {
              bind: "return",
              title: "Open agent session",
              group: "Agents",
              run: () => open(rows()[at()]?.sessionID),
            },
            {
              bind: "left,h",
              title: "Parent session",
              group: "Agents",
              run: () =>
                open(rows()[at()]?.parentID ?? props.context.data.session.get(props.current)?.parentID ?? undefined),
            },
            { bind: "escape", title: "Leave agents", group: "Agents", run: () => props.onBlur?.() },
          ]
        : [
            {
              bind: "left,up",
              title: "Previous agent",
              group: "Agents",
              run: () => setSelected(children()[Math.max(0, selectedIndex() - 1)]!.id),
            },
            {
              bind: "right,down",
              title: "Next agent",
              group: "Agents",
              run: () => setSelected(children()[Math.min(children().length - 1, selectedIndex() + 1)]!.id),
            },
            {
              bind: "return",
              title: "Open agent session",
              group: "Agents",
              run: () => open(children()[selectedIndex()]?.id),
            },
            { bind: "escape", title: "Leave agents", group: "Agents", run: () => props.onBlur?.() },
          ],
  }))
  return (
    <box
      width="100%"
      flexDirection="column"
      flexShrink={0}
      onSizeChange={function () {
        setWidth(this.width)
      }}
    >
      <Show when={list().length > 0 && run()}>
        {(item) => (
          <box paddingLeft={1}>
            <PipelineLine
              theme={theme()}
              run={item()}
              stages={list()}
              now={now()}
              pulse={pulse()}
              onOpen={props.onOpenRun}
            />
          </box>
        )}
      </Show>
      <Show when={style() !== "palette" && (style() === "tree" ? rows().length > 0 : children().length > 0)}>
        <Show
          when={style() === "tree"}
          fallback={
            <box width="100%" height={1} flexShrink={0} flexDirection="row" paddingLeft={1} gap={1}>
              <text fg={theme().text.muted} wrapMode="none" flexShrink={0}>
                agents
              </text>
              <Show when={first() > 0}>
                <text fg={theme().text.muted} wrapMode="none">
                  +{first()}
                </text>
              </Show>
              <For each={shown()}>
                {(child, index) => (
                  <text
                    wrapMode="none"
                    fg={
                      props.focused && selected() === child.id
                        ? theme().text.formfield.focused
                        : child.id === props.current
                          ? theme().text.base
                          : theme().text.action.secondary.base
                    }
                    onMouseUp={() => open(child.id)}
                  >
                    {style() === "tabs" ? `${first() + index() + 1} ` : ""}
                    {props.focused && selected() === child.id ? "▸" : child.id === props.current ? "●" : "◆"}{" "}
                    {Locale.truncateWidth(
                      [child.session?.agent, child.session?.title].filter(Boolean).join(": ") || child.id,
                      cellWidth(),
                    )}
                  </text>
                )}
              </For>
              <Show when={first() + shown().length < children().length}>
                <text fg={theme().text.muted} wrapMode="none">
                  +{children().length - first() - shown().length}
                </text>
              </Show>
            </box>
          }
        >
          <AgentTreeView theme={theme()} rows={rows()} pulse={pulse()} onOpen={open} />
        </Show>
      </Show>
      <Show when={props.focused && style() !== "palette"}>
        <text paddingLeft={1} wrapMode="none" truncate fg={theme().text.muted}>
          {style() === "tree"
            ? "↑↓ move · ⏎ open · ← parent session · esc back"
            : "alt 1-9 open · ← → walk · ⏎ open · esc back"}
        </text>
      </Show>
    </box>
  )
}

type Unit = { step: WorkflowStep; task?: TaskInfo }

const stepMark = (state: WorkflowStep["state"]): Mark =>
  state === "completed"
    ? "done"
    : state === "running" || state === "waiting"
      ? "active"
      : state === "pending"
        ? "pending"
        : "failed"

const lines = (text: string | undefined, n: number) =>
  (text ?? "")
    .trim()
    .split("\n")
    .filter((line) => line.trim())
    .slice(0, n)

function resultText(unit: Unit): string | undefined {
  if (unit.step.error) return unit.step.error
  if (unit.task?.error) return unit.task.error
  if (unit.task?.result) return unit.task.result
  const res = unit.step.result
  if (res && typeof res === "object" && "text" in res && typeof res.text === "string") return res.text
  if (res && typeof res === "object" && "checks" in res && Array.isArray(res.checks))
    return res.checks
      .map(
        (c: { command?: string; ok?: boolean; code?: number }) => `${c.ok ? "✓" : "×"} ${c.command} · exit ${c.code}`,
      )
      .join("\n")
  return undefined
}

/** The last tool calls an agent made, for the detail pane under its row. */
function calls(context: Context, u: Unit) {
  const id = u.task?.sessionID
  if (!id) return []
  return context.data.session.message
    .list(id)
    .flatMap((msg) => (msg.type === "assistant" ? msg.content.filter((p) => p.type === "tool") : []))
    .slice(-5)
}

export function WorkflowPage(props: { context: Context; sessionID: string; runID?: string; onBack: () => void }) {
  const context = props.context
  const theme = () => context.theme
  const dims = useTerminalDimensions()
  const run = createMemo(() => {
    const list = orchestration.runs[props.sessionID]
    if (props.runID) return list?.find((item) => item.id === props.runID)
    return currentRun(props.sessionID)
  })
  const tasks = createMemo(() => orchestration.tasks[props.sessionID] ?? [])
  const activeRun = createMemo(() => {
    const item = run()
    return item !== undefined && live(item)
  })
  const wide = () => dims().width >= 90
  const now = useNow(() => true)
  const pulse = () => pulseAt(now(), activeRun())
  const list = createMemo(() => {
    const item = run()
    return item ? stages(item, orchestration.steps[item.id] ?? [], tasks()) : []
  })
  const agents = createMemo(() => list().flatMap((stage) => stage.units))
  const [sel, setSel] = createSignal(-1)
  const [drill, setDrill] = createSignal(false)
  const [unit, setUnit] = createSignal(0)
  const selected = () => (sel() < 0 ? focus(list()) : Math.min(sel(), list().length - 1))
  const stage = () => list()[selected()]
  const units = createMemo<Unit[]>(() => {
    const cur = stage()
    if (!cur) return []
    return cur.units.map((step) => ({
      step,
      task: cur.tasks.find((t) => t.id === step.taskID || t.workflow?.stepID === step.id),
    }))
  })
  const picked = () => units()[Math.min(unit(), units().length - 1)]
  createEffect(
    on(
      () => picked()?.task?.sessionID,
      (id) => {
        if (id && (drill() || wide())) void context.data.session.message.sync(id).catch(() => {})
      },
    ),
  )
  const toast = (message: string, variant: "info" | "error" = "info") => context.ui.toast.show({ message, variant })
  const act = (name: "pause" | "resume" | "retry" | "cancel") => {
    const item = run()
    if (!item) return
    const call = context.client.workflow[name]({ runID: item.id })
    void call.catch((err: unknown) => toast(err instanceof Error ? err.message : String(err), "error"))
  }
  const save = async () => {
    const item = run()
    if (!item) return
    if (!item.path) return toast("This run has no script to save", "error")
    const name = await context.ui.dialog.prompt({ title: "Save workflow", placeholder: item.workflow })
    if (!name) return
    const scope = await context.ui.dialog.select({
      title: `Save ${name} where?`,
      options: [
        { title: "Project", value: "project", description: ".supercode/workflows in this repository" },
        { title: "Global", value: "global", description: "every project on this machine" },
      ],
    })
    if (!scope) return
    await context.client.workflow
      .save({ runID: item.id, name, scope: scope as "project" | "global" })
      .then((definition) => toast(`Saved ${definition.name}; run it with /workflow ${definition.name}`, "info"))
      .catch((error: unknown) => toast(error instanceof Error ? error.message : String(error), "error"))
  }
  const move = (delta: number) => {
    if (drill() || wide()) return setUnit((idx) => Math.max(0, Math.min(units().length - 1, idx + delta)))
    setSel(Math.max(0, Math.min(list().length - 1, selected() + delta)))
  }

  context.keymap.layer(() => ({
    commands: [
      {
        bind: "left,h",
        title: "Previous stage",
        group: "Workflow",
        run: () => (drill() ? undefined : setSel(Math.max(0, selected() - 1))),
      },
      {
        bind: "right,l",
        title: "Next stage",
        group: "Workflow",
        run: () => (drill() ? undefined : setSel(Math.min(list().length - 1, selected() + 1))),
      },
      {
        bind: "up,k",
        title: "Previous agent",
        group: "Workflow",
        run: () => (drill() || wide() ? move(-1) : undefined),
      },
      {
        bind: "down,j",
        title: "Next agent",
        group: "Workflow",
        run: () => (drill() || wide() ? move(1) : undefined),
      },
      {
        bind: "return",
        title: "Open agent session",
        group: "Workflow",
        run: () => {
          if (wide()) {
            const id = picked()?.task?.sessionID
            if (id) context.ui.router.navigate({ type: "session", sessionID: id })
            return
          }
          if (!drill()) {
            setUnit(0)
            return void setDrill(true)
          }
          const id = picked()?.task?.sessionID
          if (id) context.ui.router.navigate({ type: "session", sessionID: id })
        },
      },
      {
        bind: "escape",
        title: "Back",
        group: "Workflow",
        run: () => (drill() ? void setDrill(false) : props.onBack()),
      },
      {
        bind: "s",
        title: "Save workflow script",
        group: "Workflow",
        enabled: () => run()?.path !== undefined,
        run: () => void save(),
      },
      {
        bind: "p",
        title: "Pause or resume workflow",
        group: "Workflow",
        run: () => act(run()?.status === "paused" ? "resume" : "pause"),
      },
      { bind: "r", title: "Retry workflow", group: "Workflow", run: () => act("retry") },
      { bind: "x", title: "Cancel workflow", group: "Workflow", run: () => act("cancel") },
    ],
  }))

  const header = () => {
    const item = run()
    if (!item) return ""
    const end = item.time.completed ?? (live(item) ? now() : item.time.updated)
    const done = agents().filter((step) => step.state === "completed").length
    return [item.workflow, item.status, `${done}/${agents().length} agents`, clock(end - item.time.created)].join(SEP)
  }
  const hints = () =>
    [
      wide() ? "←→ phase" : "←→ stage",
      wide() || drill() ? "↑↓ agent" : "",
      wide() || drill() ? "enter open session" : "enter details",
      run()?.path ? "s save" : "",
      run()?.status === "paused" ? "p resume" : "p pause",
      "r retry",
      "x stop",
      "esc back",
    ]
      .filter(Boolean)
      .join(SEP)
  const phaseWidth = () => Math.max(22, Math.min(34, Math.floor(dims().width * 0.28)))
  const agentMeta = (u: Unit) => {
    const start = u.step.time.started ?? u.task?.time.started
    const end = u.step.time.completed ?? (u.step.state === "running" ? now() : u.step.time.updated)
    const used = u.task?.sessionID ? tokens(context.data.session.message.list(u.task.sessionID)) : 0
    return [
      u.task?.agent ?? u.step.kind,
      u.task?.model,
      used ? count(used) : "",
      start === undefined ? "" : clock(end - start),
    ]
      .filter(Boolean)
      .join(SEP)
  }

  return (
    <box
      width={dims().width}
      height={dims().height}
      backgroundColor={theme().background.base}
      flexDirection="column"
      paddingLeft={2}
      paddingRight={2}
      paddingTop={1}
    >
      <Show
        when={run()}
        fallback={
          <text fg={theme().text.muted} wrapMode="none">
            No workflow in this session{SEP}esc back
          </text>
        }
      >
        {(item) => (
          <box flexDirection="column" flexGrow={1} minHeight={0} gap={1}>
            <box flexDirection="column" flexShrink={0}>
              <text wrapMode="none" truncate fg={theme().text.base}>
                <span style={{ fg: activeRun() ? accent(theme()) : theme().text.muted }}>
                  {activeRun()
                    ? pulse()
                    : GLYPH[
                        item().status === "failed" ? "failed" : item().status === "completed" ? "done" : "pending"
                      ]}{" "}
                </span>
                {header()}
              </text>
              <Show when={item().input}>
                <text wrapMode="none" truncate fg={theme().text.muted}>
                  {"  "}
                  {item().input}
                </text>
              </Show>
              <Show
                when={
                  item().status === "failed" || item().status === "paused" ? (item().error ?? item().reason) : undefined
                }
              >
                {(why) => (
                  <text
                    wrapMode="word"
                    fg={item().status === "failed" ? theme().text.feedback.error.base : theme().text.muted}
                  >
                    {"  "}
                    {lines(why(), 2).join(" ")}
                  </text>
                )}
              </Show>
            </box>
            <Show
              when={wide()}
              fallback={
                <>
                  <PipelineGraph
                    theme={theme()}
                    stages={list()}
                    selected={selected()}
                    width={dims().width - 4}
                    now={now()}
                    pulse={pulse()}
                    onSelect={(idx) => {
                      setSel(idx)
                      setDrill(false)
                    }}
                  />
                  <Show when={stage()}>
                    {(cur) => (
                      <box flexDirection="column" flexGrow={1} minHeight={0}>
                        <text wrapMode="none" truncate fg={theme().text.base}>
                          {stageSummary(cur(), now())}
                          <Show when={!drill() && units().length > 0}>
                            <span style={{ fg: theme().text.muted }}>
                              {SEP}
                              {units().length} {units().length === 1 ? "step" : "steps"}
                            </span>
                          </Show>
                        </text>
                        <Show when={drill()}>
                          <StageUnits
                            context={context}
                            units={units()}
                            selected={Math.min(unit(), units().length - 1)}
                            now={now()}
                            pulse={pulse()}
                            onSelect={setUnit}
                          />
                        </Show>
                      </box>
                    )}
                  </Show>
                </>
              }
            >
              <box flexDirection="row" flexGrow={1} minHeight={0} gap={2}>
                <box width={phaseWidth()} flexShrink={0} flexDirection="column">
                  <text wrapMode="none" fg={theme().text.muted}>
                    phases
                  </text>
                  <For each={list()}>
                    {(entry, idx) => (
                      <box
                        height={1}
                        flexDirection="row"
                        gap={1}
                        backgroundColor={idx() === selected() ? theme().background.action.primary.focused : undefined}
                        onMouseUp={() => {
                          setSel(idx())
                          setUnit(0)
                        }}
                      >
                        <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
                          <span style={{ fg: tone(theme(), entry.paused ? "pending" : entry.mark) }}>
                            {entry.paused ? GLYPH.pending : GLYPH[entry.mark]}{" "}
                          </span>
                          <span
                            style={{
                              fg:
                                idx() === selected()
                                  ? theme().text.action.primary.focused
                                  : entry.mark === "pending"
                                    ? theme().text.muted
                                    : theme().text.base,
                            }}
                          >
                            {idx() + 1} {entry.name}
                          </span>
                        </text>
                        <text wrapMode="none" flexShrink={0} fg={theme().text.muted}>
                          {entry.total > 0 ? `${entry.done}/${entry.total}` : ""}
                        </text>
                      </box>
                    )}
                  </For>
                </box>
                <box flexGrow={1} minWidth={0} flexDirection="column">
                  <text wrapMode="none" truncate fg={theme().text.base}>
                    {stage()
                      ? `${stage()!.name}${SEP}${units().length} ${units().length === 1 ? "agent" : "agents"}`
                      : ""}
                  </text>
                  <For each={units()}>
                    {(u, idx) => {
                      const on = () => idx() === Math.min(unit(), units().length - 1)
                      const mark = () => stepMark(u.step.state)
                      return (
                        <box flexDirection="column">
                          <box
                            height={1}
                            flexDirection="row"
                            gap={2}
                            backgroundColor={on() ? theme().background.action.primary.focused : undefined}
                            onMouseUp={() => setUnit(idx())}
                          >
                            <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
                              <span>{"  "}</span>
                              <span style={{ fg: tone(theme(), mark()) }}>
                                {mark() === "active" ? pulse() : GLYPH[mark()]}{" "}
                              </span>
                              <span style={{ fg: on() ? theme().text.action.primary.focused : theme().text.base }}>
                                {u.step.title}
                              </span>
                            </text>
                            <text wrapMode="none" flexShrink={0} fg={theme().text.muted}>
                              {agentMeta(u)}
                            </text>
                          </box>
                          <Show when={on()}>
                            <box flexDirection="column" paddingLeft={4}>
                              <For each={calls(context, u)}>
                                {(part) => {
                                  const failed = () => part.state.status === "error"
                                  const busy = () => running(part)
                                  const tgt = () => target(part, (value) => context.ui.format.path(value))
                                  const out = () => outcome(part)
                                  return (
                                    <text
                                      wrapMode="none"
                                      truncate
                                      fg={failed() ? theme().text.feedback.error.base : theme().text.muted}
                                    >
                                      <span style={{ fg: busy() ? accent(theme()) : undefined }}>
                                        {failed() ? GLYPH.failed : busy() ? pulse() : "•"}
                                      </span>{" "}
                                      {busy() ? verb(part.name).ing : verb(part.name).past}
                                      {tgt() ? ` ${tgt()}` : ""}
                                      {out() ? `${SEP}${out()}` : ""}
                                    </text>
                                  )
                                }}
                              </For>
                              <For each={lines(resultText(u), 4)}>
                                {(line) => (
                                  <text
                                    wrapMode="none"
                                    truncate
                                    fg={
                                      u.step.error || u.task?.error
                                        ? theme().text.feedback.error.base
                                        : theme().text.base
                                    }
                                  >
                                    {line}
                                  </text>
                                )}
                              </For>
                            </box>
                          </Show>
                        </box>
                      )
                    }}
                  </For>
                </box>
              </box>
            </Show>
            <text flexShrink={0} wrapMode="none" truncate fg={theme().text.muted}>
              {hints()}
            </text>
          </box>
        )}
      </Show>
    </box>
  )
}

function StageUnits(props: {
  context: Context
  units: Unit[]
  selected: number
  now: number
  pulse: string
  onSelect: (idx: number) => void
}) {
  const theme = () => props.context.theme
  const fmt = (path: string) => props.context.ui.format.path(path)
  const meta = (u: Unit) => {
    const start = u.step.time.started ?? u.task?.time.started
    const end = u.step.time.completed ?? (u.step.state === "running" ? props.now : u.step.time.updated)
    const used = u.task?.sessionID ? tokens(props.context.data.session.message.list(u.task.sessionID)) : 0
    return [u.task?.agent ?? u.step.kind, start === undefined ? "" : clock(end - start), used ? count(used) : ""]
      .filter(Boolean)
      .join(SEP)
  }
  return (
    <box flexDirection="column" marginTop={1}>
      <Show when={props.units.length === 0}>
        <text fg={theme().text.muted}>Nothing ran in this stage yet</text>
      </Show>
      <For each={props.units}>
        {(u, idx) => {
          const on = () => idx() === props.selected
          const mark = () => stepMark(u.step.state)
          return (
            <box flexDirection="column">
              <box
                height={1}
                flexDirection="row"
                gap={2}
                backgroundColor={on() ? theme().background.action.primary.focused : undefined}
                onMouseUp={() => props.onSelect(idx())}
              >
                <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
                  <span>{"  "}</span>
                  <span style={{ fg: tone(theme(), mark()) }}>
                    {mark() === "active" ? props.pulse : GLYPH[mark()]}{" "}
                  </span>
                  <span style={{ fg: on() ? theme().text.action.primary.focused : theme().text.base }}>
                    {u.step.title}
                  </span>
                </text>
                <text wrapMode="none" flexShrink={0} fg={theme().text.muted}>
                  {meta(u)}
                </text>
              </box>
              <Show when={on()}>
                <box flexDirection="column" paddingLeft={4}>
                  <For each={calls(props.context, u)}>
                    {(part) => {
                      const failed = () => part.state.status === "error"
                      const busy = () => running(part)
                      const tgt = () => target(part, fmt)
                      const out = () => outcome(part)
                      return (
                        <text
                          wrapMode="none"
                          truncate
                          fg={failed() ? theme().text.feedback.error.base : theme().text.muted}
                        >
                          <span style={{ fg: busy() ? accent(theme()) : undefined }}>
                            {failed() ? GLYPH.failed : busy() ? props.pulse : "•"}
                          </span>{" "}
                          {busy() ? verb(part.name).ing : verb(part.name).past}
                          {tgt() ? ` ${tgt()}` : ""}
                          {out() ? `${SEP}${out()}` : ""}
                        </text>
                      )
                    }}
                  </For>
                  <For each={lines(resultText(u), 6)}>
                    {(line) => (
                      <text
                        wrapMode="none"
                        truncate
                        fg={u.step.error || u.task?.error ? theme().text.feedback.error.base : theme().text.base}
                      >
                        {line}
                      </text>
                    )}
                  </For>
                  <Show when={u.task?.sessionID}>
                    <text fg={theme().text.muted}>enter opens this agent's session</text>
                  </Show>
                </box>
              </Show>
            </box>
          )
        }}
      </For>
    </box>
  )
}
