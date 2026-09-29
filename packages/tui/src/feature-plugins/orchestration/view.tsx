import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import type { Plugin } from "@supercode/plugin/tui"
import { useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js"
import { agentTree, type AgentInfo } from "../../component/progress/agent-tree"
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

export function useAgentInfo(context: Context) {
  const synced = new Set<string>()
  return (task: TaskInfo): AgentInfo => {
    const id = task.sessionID
    if (!id) return {}
    if (task.status === "running" && !synced.has(id)) {
      synced.add(id)
      void context.data.session.message.sync(id).catch(() => synced.delete(id))
    }
    const messages = context.data.session.message.list(id)
    return { activity: activity(messages, context.ui.format.path), tokens: tokens(messages) }
  }
}

export function Progress(props: {
  context: Context
  sessionID: string
  focused?: boolean
  animate?: boolean
  onBlur?: () => void
  onOpenRun?: () => void
}) {
  const theme = () => props.context.theme
  const animate = () => props.animate ?? true
  const tasks = createMemo(() => orchestration.tasks[props.sessionID] ?? [])
  const run = createMemo(() => currentRun(props.sessionID))
  const busy = createMemo(
    () =>
      tasks().some((t) => t.status === "running" || t.status === "pending" || t.status === "waiting") ||
      (run() !== undefined && live(run()!)),
  )
  const ticking = createMemo(() => animate() && tasks().length + (run() ? 1 : 0) > 0)
  const now = useNow(ticking)
  const pulse = () => pulseAt(now(), animate() && busy())
  const info = useAgentInfo(props.context)
  const tree = createMemo(() => agentTree(tasks(), now(), info))
  const list = createMemo(() => {
    const item = run()
    if (!item || !UNSETTLED.has(item.status)) return []
    return stages(item, orchestration.steps[item.id] ?? [], tasks())
  })
  const [sel, setSel] = createSignal(0)
  const rows = () => tree().rows
  const open = (id: string | undefined) => {
    if (!id) return
    props.onBlur?.()
    props.context.ui.router.navigate({ type: "session", sessionID: id })
  }
  createEffect(() => {
    if (props.focused && rows().length === 0) props.onBlur?.()
  })
  createEffect(on(() => props.focused, (on) => on && setSel(0)))
  props.context.keymap.layer(() => ({
    enabled: () => Boolean(props.focused) && rows().length > 0,
    priority: 20,
    commands: [
      { bind: "up,k", title: "Previous agent", group: "Agents", run: () => void setSel((idx) => Math.max(0, idx - 1)) },
      {
        bind: "down,j",
        title: "Next agent",
        group: "Agents",
        run: () => void setSel((idx) => Math.min(rows().length - 1, idx + 1)),
      },
      { bind: "return", title: "Open agent session", group: "Agents", run: () => open(rows()[sel()]?.sessionID) },
      { bind: "escape", title: "Leave agents", group: "Agents", run: () => props.onBlur?.() },
    ],
  }))
  return (
    <box flexDirection="column" flexShrink={0}>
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
      <AgentTreeView
        theme={theme()}
        tree={tree()}
        pulse={pulse()}
        selected={props.focused ? Math.min(sel(), rows().length - 1) : undefined}
        onOpen={open}
      />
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
      .map((c: { command?: string; ok?: boolean; code?: number }) => `${c.ok ? "✓" : "×"} ${c.command} · exit ${c.code}`)
      .join("\n")
  return undefined
}

export function WorkflowPage(props: { context: Context; sessionID: string; onBack: () => void }) {
  const context = props.context
  const theme = () => context.theme
  const dims = useTerminalDimensions()
  const run = createMemo(() => currentRun(props.sessionID))
  const tasks = createMemo(() => orchestration.tasks[props.sessionID] ?? [])
  const running = createMemo(() => {
    const item = run()
    return item !== undefined && live(item)
  })
  const now = useNow(() => true)
  const pulse = () => pulseAt(now(), running())
  const list = createMemo(() => {
    const item = run()
    return item ? stages(item, orchestration.steps[item.id] ?? [], tasks()) : []
  })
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
        if (id && drill()) void context.data.session.message.sync(id).catch(() => {})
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
  const move = (delta: number) => {
    if (drill()) return setUnit((idx) => Math.max(0, Math.min(units().length - 1, idx + delta)))
    setSel(Math.max(0, Math.min(list().length - 1, selected() + delta)))
  }

  context.keymap.layer(() => ({
    commands: [
      { bind: "left,h", title: "Previous stage", group: "Workflow", run: () => (drill() ? undefined : move(-1)) },
      { bind: "right,l", title: "Next stage", group: "Workflow", run: () => (drill() ? undefined : move(1)) },
      { bind: "up,k", title: "Previous agent", group: "Workflow", run: () => (drill() ? move(-1) : undefined) },
      { bind: "down,j", title: "Next agent", group: "Workflow", run: () => (drill() ? move(1) : undefined) },
      {
        bind: "return",
        title: "Open stage",
        group: "Workflow",
        run: () => {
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
    return [item.workflow, item.status, clock(end - item.time.created)].join(SEP)
  }
  const hints = () =>
    [
      drill() ? "↑↓ agent" : "←→ stage",
      drill() ? "enter open session" : "enter details",
      "esc back",
      run()?.status === "paused" ? "p resume" : "p pause",
      "r retry",
      "x cancel",
    ].join(SEP)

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
                <span style={{ fg: running() ? accent(theme()) : theme().text.muted }}>
                  {running() ? pulse() : GLYPH[item().status === "failed" ? "failed" : item().status === "completed" ? "done" : "pending"]}{" "}
                </span>
                {header()}
              </text>
              <Show when={item().input}>
                <text wrapMode="none" truncate fg={theme().text.muted}>
                  {"  "}
                  {item().input}
                </text>
              </Show>
              <Show when={item().status === "failed" || item().status === "paused" ? item().error ?? item().reason : undefined}>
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
  const calls = (u: Unit) => {
    const id = u.task?.sessionID
    if (!id) return []
    return props.context.data.session.message
      .list(id)
      .flatMap((msg) => (msg.type === "assistant" ? msg.content.filter((p) => p.type === "tool") : []))
      .slice(-5)
  }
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
                  <For each={calls(u)}>
                    {(part) => {
                      const failed = () => part.state.status === "error"
                      const busy = () => running(part)
                      const tgt = () => target(part, fmt)
                      const out = () => outcome(part)
                      return (
                        <text wrapMode="none" truncate fg={failed() ? theme().text.feedback.error.base : theme().text.muted}>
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

