import type { Plugin } from "@supercode/plugin/tui"
import { TextAttributes } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js"
import { Locale } from "../../util/locale"
import { agentTree, appendUnlistedSessions, treeRows } from "../../component/progress/agent-tree"
import { AgentTreeView } from "../../component/progress/agent-tree-view"
import { clock, GLYPH, SEP } from "../../component/progress/format"
import { live } from "../../component/progress/pipeline"
import { pulseAt, useNow } from "../../component/progress/pulse"
import { activity, outputTokens as tokens } from "../../component/progress/verb"
import { currentRun, orchestration } from "../../context/orchestration"
import { errorMessage } from "../../util/error"
import { rememberedInput, saveWorkflow, startWorkflow } from "./actions"
import { openWorkflowLauncher } from "./dialog-workflow"
import { lines } from "./evidence"
import {
  agentCounts,
  elapsed,
  focusIndex,
  panelCounts,
  panelRows,
  phaseWord,
  quiet,
  rowMeta,
  STATE_GLYPH,
  stateLabel,
  stateTone,
  type PanelRow,
  type RowState,
} from "./panel-model"

type Context = Plugin.Context

export const ROUTE = "workflow"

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
  const agents = createMemo(() => {
    const item = run()
    if (!item) return 0
    const taskIDs = new Set((orchestration.steps[item.id] ?? []).flatMap((step) => (step.taskID ? [step.taskID] : [])))
    return tasks().filter((task) => taskIDs.has(task.id) || task.workflow?.runID === item.id).length
  })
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
      <Show when={run()}>
        {(item) => (
          <text paddingLeft={1} wrapMode="none" truncate fg={theme().text.muted} onMouseUp={() => props.onOpenRun?.()}>
            <span style={{ fg: theme().text.base }}>{item().workflow}</span>
            <span>{SEP}</span>
            <span style={{ fg: live(item()) ? theme().text.activity : theme().text.muted }}>{item().status}</span>
            <Show when={style() !== "palette" && agents() > 0}>
              <span>{SEP}</span>
              <span>{agents()} agents</span>
            </Show>
          </text>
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
                    {props.focused && selected() === child.id ? "▸" : child.id === props.current ? "●" : "›"}{" "}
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

const UNSETTLED_ROW = new Set<RowState>(["pending", "ready", "blocked", "running", "waiting", "failed", "timed_out"])

/** The phase the run is working in: the phase above its current step, or above the first unsettled row. */
function phaseOf(rows: readonly PanelRow[], currentStep: string | undefined): string | undefined {
  const anchor = currentStep ? rows.findIndex((row) => row.id === currentStep) : -1
  const index = anchor >= 0 ? anchor : rows.findIndex((row) => row.kind !== "phase" && UNSETTLED_ROW.has(row.state))
  if (index < 0) return undefined
  return rows.slice(0, index + 1).findLast((row) => row.kind === "phase")?.title
}

/**
 * The run navigator: phases are headers, steps are rows, and the cursor walks
 * them with the selected row's evidence below. The panel shows the same rows.
 */
export function WorkflowPage(props: {
  context: Context
  sessionID: string
  runID?: string
  /** Opens a run's page; used by the launcher for runs from other sessions. */
  onOpenRun: (sessionID: string, runID: string) => void
  onBack: () => void
}) {
  const context = props.context
  const theme = () => context.theme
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
  const now = useNow(() => true)
  const pulse = () => pulseAt(now(), activeRun())
  const rows = createMemo(() => {
    const item = run()
    return item ? panelRows(orchestration.steps[item.id] ?? [], tasks(), new Set()) : []
  })
  const counts = createMemo(() => panelCounts(rows()))
  const agents = createMemo(() => agentCounts(rows()))
  const [cursor, setCursor] = createSignal(-1)
  const at = () => (cursor() < 0 ? focusIndex(rows()) : Math.max(0, Math.min(rows().length - 1, cursor())))
  const current = (): PanelRow | undefined => rows()[at()]
  const move = (delta: number) => setCursor(Math.max(0, Math.min(rows().length - 1, at() + delta)))
  const toast = (message: string, variant: "info" | "error" = "info") => context.ui.toast.show({ message, variant })
  const act = (name: "pause" | "resume" | "retry" | "cancel") => {
    const item = run()
    if (!item) return
    void context.client.workflow[name]({ runID: item.id }).catch((error: unknown) =>
      toast(errorMessage(error), "error"),
    )
  }
  const open = () => {
    const row = current()
    if (!row?.sessionID) return toast("No session behind this row yet", "info")
    context.ui.router.navigate({ type: "session", sessionID: row.sessionID })
  }
  const again = async () => {
    const item = run()
    if (!item) return
    const input = await context.ui.dialog.prompt({
      title: `Run ${item.workflow}`,
      description: item.input,
      placeholder: "What should it do? (optional when a goal is set)",
      value: rememberedInput(context, item.workflow) ?? item.input,
    })
    if (input === undefined) return
    await startWorkflow(
      context,
      props.sessionID,
      item.workflow,
      input,
      item.source === "dynamic" ? item.path : undefined,
    )
  }
  const launch = () => openWorkflowLauncher({ context, sessionID: props.sessionID, onOpenRun: props.onOpenRun })

  context.keymap.layer(() => ({
    commands: [
      { bind: "up,k", title: "Previous step", group: "Workflow", run: () => move(-1) },
      { bind: "down,j", title: "Next step", group: "Workflow", run: () => move(1) },
      { bind: "return", title: "Open the step's session", group: "Workflow", run: open },
      { bind: "w", title: "Workflows", group: "Workflow", run: launch },
      {
        bind: "s",
        title: "Save workflow script",
        group: "Workflow",
        enabled: () => run()?.path !== undefined,
        run: () => {
          const item = run()
          if (item) void saveWorkflow(context, item)
        },
      },
      {
        bind: "a",
        title: "Run again",
        group: "Workflow",
        enabled: () => run() !== undefined,
        run: () => void again(),
      },
      {
        bind: "p",
        title: "Pause or resume workflow",
        group: "Workflow",
        run: () => act(run()?.status === "paused" ? "resume" : "pause"),
      },
      { bind: "r", title: "Retry workflow", group: "Workflow", run: () => act("retry") },
      { bind: "x", title: "Cancel workflow", group: "Workflow", run: () => act("cancel") },
      { bind: "escape", title: "Back", group: "Workflow", run: () => props.onBack() },
    ],
  }))

  const header = () => {
    const item = run()
    if (!item) return ""
    const end = item.time.completed ?? (live(item) ? now() : item.time.updated)
    const total = counts()
    return [
      item.workflow,
      item.status,
      `${total.done}/${total.total} steps`,
      agents().total > 0 ? `${agents().done}/${agents().total} agents` : "",
      agents().running > 0 ? `${agents().running} running` : "",
      total.failed > 0 ? `${total.failed} failed` : "",
      phaseOf(rows(), item.currentStep),
      clock(end - item.time.created),
    ]
      .filter(Boolean)
      .join(SEP)
  }
  const hints = () =>
    [
      "↑↓ move",
      current()?.sessionID ? "⏎ open session" : "",
      "w workflows",
      run()?.path ? "s save" : "",
      "a run again",
      run()?.status === "paused" ? "p resume" : "p pause",
      "r retry",
      "x stop",
      "esc back",
    ]
      .filter(Boolean)
      .join(SEP)

  return (
    <box
      width="100%"
      height="100%"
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
            No workflow in this session{SEP}w workflows{SEP}esc back
          </text>
        }
      >
        {(item) => (
          <box flexDirection="column" flexGrow={1} minHeight={0} gap={1} justifyContent="flex-start">
            <box flexDirection="column" flexShrink={0}>
              <text wrapMode="none" truncate fg={theme().text.base}>
                <span style={{ fg: activeRun() ? theme().text.activity : theme().text.muted }}>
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
            <box flexShrink={1} minHeight={0} flexDirection="column">
              <Show
                when={rows().length > 0}
                fallback={
                  <text fg={theme().text.muted}>
                    {item().status === "queued" || item().status === "running"
                      ? "No steps recorded yet"
                      : "This run recorded no steps"}
                  </text>
                }
              >
                <For each={rows()}>
                  {(row, index) => (
                    <box
                      height={1}
                      flexDirection="row"
                      gap={2}
                      paddingLeft={row.depth * 2}
                      backgroundColor={index() === at() ? theme().background.action.primary.focused : undefined}
                      onMouseUp={() => setCursor(index())}
                    >
                      <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
                        <span>{"  "}</span>
                        <span style={{ fg: stateTone(theme(), row.state) }}>
                          {row.state === "running" ? pulse() : STATE_GLYPH[row.state]}{" "}
                        </span>
                        <span
                          style={{
                            fg: index() === at() ? theme().text.action.primary.focused : theme().text.base,
                            attributes: row.kind === "phase" ? TextAttributes.BOLD : undefined,
                          }}
                        >
                          {row.title}
                        </span>
                      </text>
                      <text
                        wrapMode="none"
                        truncate
                        flexShrink={1}
                        minWidth={0}
                        fg={row.error ? theme().text.feedback.error.base : theme().text.muted}
                      >
                        {row.kind === "phase"
                          ? `${row.groupDone ?? 0}/${row.groupTotal ?? 0}${SEP}${phaseWord(rows(), index())}`
                          : rowMeta(row, now())}
                      </text>
                    </box>
                  )}
                </For>
              </Show>
            </box>
            <Show when={current()}>
              {(row) => (
                <box flexDirection="column" flexShrink={0}>
                  <StepDetail context={context} row={row()} now={now()} />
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

/** The selected row's evidence: state, agent, attempt, duration and the error or result excerpt. */
function StepDetail(props: { context: Context; row: PanelRow; now: number }) {
  const theme = () => props.context.theme
  const meta = () => {
    const used = elapsed(props.row, props.now)
    return [
      stateLabel(props.row.state),
      props.row.attempt > 1 ? `attempt ${props.row.attempt}` : "",
      props.row.owner ?? props.row.kind,
      used === undefined ? "" : clock(used),
    ]
      .filter(Boolean)
      .join(SEP)
  }
  return (
    <box flexDirection="column">
      <text wrapMode="none" truncate fg={props.row.error ? theme().text.feedback.error.base : theme().text.base}>
        {meta()}
      </text>
      <Show when={props.row.blockedBy.length > 0}>
        <text wrapMode="none" truncate fg={theme().text.feedback.warning.base}>
          blocked by {props.row.blockedBy.join(", ")}
        </text>
      </Show>
      <Show when={props.row.error ?? props.row.evidence}>
        {(text) => (
          <For each={lines(text(), 3)}>
            {(line) => (
              <text
                wrapMode="none"
                truncate
                fg={props.row.error ? theme().text.feedback.error.base : theme().text.muted}
              >
                {line}
              </text>
            )}
          </For>
        )}
      </Show>
      <Show when={quiet(props.row, props.now)}>
        <text wrapMode="none" truncate fg={theme().text.feedback.warning.base}>
          no update for {clock(props.now - props.row.updated)} — heuristic, not a failure
        </text>
      </Show>
      <Show when={props.row.sessionID}>
        <text wrapMode="none" truncate fg={theme().text.muted}>
          enter opens this agent's session
        </text>
      </Show>
    </box>
  )
}
