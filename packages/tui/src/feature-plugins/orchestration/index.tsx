import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import { Plugin } from "@supercode/plugin/tui"
import { createEffect, createMemo, For, on, Show } from "solid-js"
import {
  activeRun,
  currentRun,
  orchestration,
  setRuns,
  setSteps,
  setTasks,
  upsertRun,
  upsertStep,
  upsertTask,
} from "../../context/orchestration"

const FINISHED_SHOWN = 5
const CONTROL = ["pause", "resume", "retry", "cancel", "status"] as const
type Control = (typeof CONTROL)[number]

const TERMINAL = new Set<TaskInfo["status"]>(["completed", "failed", "cancelled", "timed_out"])

export const glyph = (status: TaskInfo["status"]) =>
  ({
    pending: "○",
    ready: "○",
    blocked: "⊘",
    running: "◐",
    waiting: "◔",
    completed: "✓",
    failed: "✗",
    cancelled: "–",
    timed_out: "⏱",
  })[status]

/** Active tasks first, in start order, then the most recent finished ones. */
export function visible(tasks: readonly TaskInfo[]) {
  const active = tasks.filter((task) => !TERMINAL.has(task.status))
  const finished = tasks
    .filter((task) => TERMINAL.has(task.status))
    .toSorted((a, b) => (b.time.completed ?? b.time.updated) - (a.time.completed ?? a.time.updated))
    .slice(0, FINISHED_SHOWN)
  return {
    rows: [...finished.toReversed(), ...active],
    hidden: tasks.length - active.length - finished.length,
  }
}

/** Parallel workflow branches carry a `/` in their step ID; their tasks indent under the branch point. */
export const depth = (task: TaskInfo) => (task.workflow?.stepID.includes("/") ? 1 : 0)

export function phase(steps: readonly WorkflowStep[] | undefined) {
  return steps?.filter((step) => step.kind === "phase").at(-1)?.title
}

export function parse(input: string): { control: Control; rest: string } | { workflow: string; input: string } | undefined {
  const text = input.trim()
  if (!text) return undefined
  const [head = "", ...tail] = text.split(/\s+/)
  if ((CONTROL as readonly string[]).includes(head)) return { control: head as Control, rest: tail.join(" ") }
  return { workflow: head, input: text.slice(head.length).trim() }
}

export default Plugin.define({
  id: "supercode.orchestration",
  setup(context) {
    const client = context.client
    const root = (sessionID: string) => context.data.session.root(sessionID)
    const toast = (message: string, variant: "info" | "success" | "warning" | "error", sessionID?: string) =>
      context.ui.toast.show({ message, variant, ...(sessionID ? { sessionID } : {}) })

    const refresh = async (sessionID: string) => {
      const [tasks, runs] = await Promise.all([
        client.task.list({ sessionID }).catch(() => undefined),
        client.workflow.list({ sessionID }).catch(() => undefined),
      ])
      if (tasks) setTasks(sessionID, [...tasks])
      if (!runs) return
      setRuns(sessionID, [...runs])
      const latest = runs[0]
      if (!latest) return
      const detail = await client.workflow.get({ runID: latest.id }).catch(() => undefined)
      if (detail) setSteps(latest.id, [...detail.steps])
    }

    const disposers = [
      context.data.on("task.updated", (event) => upsertTask(event.data.task)),
      context.data.on("workflow.step.updated", (event) => upsertStep(event.data.step)),
      context.data.on("workflow.run.updated", (event) => {
        const run = event.data.run
        const previous = orchestration.runs[run.sessionID]?.find((item) => item.id === run.id)
        upsertRun(run)
        if (previous?.status === run.status) return
        if (run.status === "completed") toast(`Workflow ${run.workflow} completed`, "success", run.sessionID)
        if (run.status === "failed")
          toast(`Workflow ${run.workflow} failed: ${run.error ?? "unknown error"}. /workflow retry resumes it.`, "error", run.sessionID)
        if (run.status === "paused" && previous)
          toast(`Workflow ${run.workflow} paused: ${run.reason ?? ""}. /workflow resume continues it.`, "warning", run.sessionID)
        if (run.status === "waiting") toast(run.reason ?? `Workflow ${run.workflow} is waiting for you`, "info", run.sessionID)
      }),
    ]

    const control = async (sessionID: string, action: Control) => {
      const run = currentRun(sessionID)
      if (!run) return toast("No workflow in this session", "warning")
      if (action === "status") {
        const steps = orchestration.steps[run.id] ?? []
        return toast(
          `${run.workflow}: ${run.status}${phase(steps) ? ` · ${phase(steps)}` : ""}${run.reason ? ` · ${run.reason}` : ""}${run.error ? ` · ${run.error}` : ""}`,
          "info",
        )
      }
      const call =
        action === "pause"
          ? client.workflow.pause({ runID: run.id })
          : action === "resume"
            ? client.workflow.resume({ runID: run.id })
            : action === "retry"
              ? client.workflow.retry({ runID: run.id })
              : client.workflow.cancel({ runID: run.id })
      await call.then(upsertRun).catch((error: unknown) => toast(message(error), "error"))
    }

    const start = async (sessionID: string, workflow: string, input: string) => {
      await client.workflow
        .start({ sessionID, workflow, ...(input ? { input } : {}) })
        .then((run) => {
          upsertRun(run)
          toast(`Started workflow ${run.workflow}`, "info")
        })
        .catch((error: unknown) => toast(message(error), "error"))
    }

    context.ui.slot({
      append: "app",
      render() {
        const route = createMemo(() => context.ui.router.current())
        const sessionID = createMemo(() => {
          const current = route()
          return current.type === "session" ? root(current.sessionID) : undefined
        })
        createEffect(
          on(sessionID, (id) => {
            if (id) void refresh(id)
          }),
        )
        context.data.on("server.connected", () => {
          const id = sessionID()
          if (id) void refresh(id)
        })

        context.keymap.layer(() => ({
          mode: "global",
          commands: [
            {
              id: "workflow.run",
              title: "Workflow",
              description: "Start a workflow, or pause, resume, retry, cancel or show the current one",
              group: "Session",
              palette: true,
              slash: { name: "workflow", aliases: ["wf"], arguments: true },
              async run(input) {
                const id = sessionID()
                if (!id) return toast("Open a session first", "warning")
                const parsed = parse(input ?? "")
                if (parsed && "control" in parsed) return control(id, parsed.control)
                if (parsed) return start(id, parsed.workflow, parsed.input)
                const definitions = await client.workflow.definition.list({ sessionID: id }).catch(() => [])
                const workflow = await context.ui.dialog.select({
                  title: "Workflow",
                  options: definitions.map((item) => ({
                    title: item.name,
                    value: item.name,
                    description: item.description,
                    footer: item.source,
                  })),
                })
                if (!workflow) return
                const text = await context.ui.dialog.prompt({
                  title: `/workflow ${workflow}`,
                  placeholder: "What should it do? (optional when a goal is set)",
                })
                if (text === undefined) return
                return start(id, workflow, text)
              },
            },
            {
              id: "task.list",
              title: "Tasks",
              description: "Open the session of a task, subagent or teammate",
              group: "Session",
              palette: true,
              slash: { name: "tasks" },
              async run() {
                const id = sessionID()
                if (!id) return toast("Open a session first", "warning")
                await refresh(id)
                const tasks = (orchestration.tasks[id] ?? []).toReversed()
                if (tasks.length === 0) return toast("No tasks in this session", "info")
                const picked = await context.ui.dialog.select({
                  title: "Tasks",
                  options: tasks.map((task) => ({
                    title: `${glyph(task.status)} ${task.title}`,
                    value: task.sessionID ?? "",
                    description: [task.agent, task.owner, task.status].filter(Boolean).join(" · "),
                    disabled: !task.sessionID,
                    category: task.workflow ? "Workflow" : task.teamID ? "Team" : "Subagents",
                  })),
                })
                if (picked) context.ui.router.navigate({ type: "session", sessionID: picked })
              },
            },
          ],
        }))

        // In the owner session Esc pauses a running workflow as well as the turn, so one press stops everything.
        // Inside a task's session Esc interrupts that child instead, which pauses the run from the server side.
        context.keymap.layer(() => ({
          enabled: () => {
            const current = route()
            const id = sessionID()
            return current.type === "session" && current.sessionID === id && activeRun(id) !== undefined
          },
          commands: [
            {
              bind: "escape",
              title: "Pause workflow",
              group: "Session",
              run: () => {
                const id = sessionID()
                if (id) void client.workflow.interrupt({ sessionID: id }).catch((error: unknown) => toast(message(error), "error"))
                return false
              },
            },
          ],
        }))
        return null
      },
    })

    context.ui.slot({
      prepend: "sidebar.content",
      render: (props) => <TaskTree context={context} sessionID={root(props.sessionID)} current={props.sessionID} />,
    })

    return () => {
      for (const dispose of disposers) dispose()
    }
  },
})

function TaskTree(props: { context: Plugin.Context; sessionID: string; current: string }) {
  const theme = props.context.theme
  const run = createMemo(() => currentRun(props.sessionID))
  const steps = createMemo(() => {
    const id = run()?.id
    return id ? orchestration.steps[id] : undefined
  })
  const tasks = createMemo(() => visible(orchestration.tasks[props.sessionID] ?? []))
  const color = (status: TaskInfo["status"]) =>
    status === "completed"
      ? theme.text.feedback.success.base
      : status === "failed" || status === "timed_out"
        ? theme.text.feedback.error.base
        : status === "running"
          ? theme.text.feedback.info.base
          : theme.text.muted
  const runColor = (status: WorkflowRun["status"]) =>
    status === "completed"
      ? theme.text.feedback.success.base
      : status === "failed"
        ? theme.text.feedback.error.base
        : status === "paused" || status === "waiting"
          ? theme.text.feedback.warning.base
          : theme.text.feedback.info.base

  return (
    <Show when={run() || tasks().rows.length > 0}>
      <box>
        <Show when={run()}>
          {(item) => (
            <box>
              <text fg={theme.text.base} wrapMode="none" truncate>
                <b>Workflow</b> {item().workflow}{" "}
                <span style={{ fg: runColor(item().status) }}>{item().status}</span>
                <Show when={phase(steps())}>
                  <span style={{ fg: theme.text.muted }}> · {phase(steps())}</span>
                </Show>
              </text>
              <Show when={item().status === "paused" || item().status === "failed"}>
                <text fg={theme.text.muted} wrapMode="word">
                  {item().status === "failed" ? (item().error ?? "") : (item().reason ?? "")}
                  {item().status === "failed" ? " · /workflow retry" : " · /workflow resume"}
                </text>
              </Show>
            </box>
          )}
        </Show>
        <Show when={tasks().rows.length > 0}>
          <text fg={theme.text.base}>
            <b>Tasks</b>
            <Show when={tasks().hidden > 0}>
              <span style={{ fg: theme.text.muted }}> (+{tasks().hidden} earlier, /tasks)</span>
            </Show>
          </text>
          <For each={tasks().rows}>
            {(task) => (
              <box
                flexDirection="row"
                gap={1}
                minWidth={0}
                paddingLeft={depth(task) * 2}
                onMouseUp={() => {
                  if (task.sessionID) props.context.ui.router.navigate({ type: "session", sessionID: task.sessionID })
                }}
              >
                <text flexShrink={0} fg={color(task.status)}>
                  {glyph(task.status)}
                </text>
                <text
                  fg={task.sessionID === props.current ? theme.text.base : theme.text.muted}
                  wrapMode="none"
                  truncate
                  flexGrow={1}
                  flexShrink={1}
                  minWidth={0}
                >
                  {task.sessionID === props.current ? <b>{task.title}</b> : task.title}
                </text>
                <Show when={task.owner ?? task.agent}>
                  <text fg={theme.text.muted} wrapMode="none" flexShrink={0}>
                    {task.owner ?? task.agent}
                  </text>
                </Show>
              </box>
            )}
          </For>
        </Show>
      </box>
    </Show>
  )
}

function message(error: unknown) {
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string") return error.message
  return String(error)
}
