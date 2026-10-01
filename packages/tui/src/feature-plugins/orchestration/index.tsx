import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import { Plugin } from "@supercode/plugin/tui"
import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js"
import {
  currentRun,
  orchestration,
  setRuns,
  setSteps,
  setTasks,
  upsertRun,
  upsertStep,
  upsertTask,
} from "../../context/orchestration"
import { useConfig } from "../../config"
import { agentTree } from "../../component/progress/agent-tree"
import { clock } from "../../component/progress/format"
import { Progress, ROUTE, WorkflowPage } from "./view"
import { ChannelList, UnreadHint } from "./channel"
import { CONVERSATIONS_ROUTE, ConversationsPage } from "./conversations"

const FINISHED_SHOWN = 5
const CONTROL = ["pause", "resume", "retry", "cancel", "status"] as const
type Control = (typeof CONTROL)[number]

const TERMINAL = new Set<TaskInfo["status"]>(["completed", "failed", "cancelled", "timed_out"])

export const glyph = (status: TaskInfo["status"]) =>
  ({
    pending: "○",
    ready: "○",
    blocked: "○",
    running: "◆",
    waiting: "○",
    completed: "✓",
    failed: "×",
    cancelled: "×",
    timed_out: "×",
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

/** Tasks nest under the task whose session started them; parallel workflow branches (a `/` in the step ID) indent once more. */
export const depth = (task: TaskInfo, tasks: readonly TaskInfo[]): number => {
  const parent = tasks.find((item) => item.sessionID === task.parentID)
  return (parent ? depth(parent, tasks) + 1 : 0) + (task.workflow?.stepID.includes("/") ? 1 : 0)
}

export function phase(steps: readonly WorkflowStep[] | undefined) {
  return steps?.filter((step) => step.kind === "phase").at(-1)?.title
}

export function parse(
  input: string,
): { control: Control; rest: string } | { workflow: string; input: string } | undefined {
  const text = input.trim()
  if (!text) return undefined
  const [head = "", ...tail] = text.split(/\s+/)
  if ((CONTROL as readonly string[]).includes(head)) return { control: head as Control, rest: tail.join(" ") }
  const rest = text.slice(head.length).trim()
  if (head !== "run" || !rest) return { workflow: head, input: rest }
  const name = rest.split(/\s+/)[0] ?? ""
  return { workflow: name, input: rest.slice(name.length).trim() }
}

/** The room a creation event should open, when it belongs to the tree the user is viewing. */
export function roomToOpen(
  event: { readonly channel: { readonly id: string; readonly rootID: string; readonly rule: string } },
  route: { readonly type: string; readonly sessionID?: string },
  root: (sessionID: string) => string,
): { readonly sessionID: string; readonly channelID: string } | undefined {
  if (event.channel.rule !== "room") return undefined
  if (route.type !== "session" || route.sessionID === undefined) return undefined
  if (root(route.sessionID) !== event.channel.rootID) return undefined
  return { sessionID: event.channel.rootID, channelID: event.channel.id }
}

export default Plugin.define({
  id: "supercode.orchestration",
  setup(context) {
    const client = context.client
    const root = (sessionID: string) => context.data.session.root(sessionID)
    const toast = (message: string, variant: "info" | "success" | "warning" | "error", sessionID?: string) =>
      context.ui.toast.show({ message, variant, ...(sessionID ? { sessionID } : {}) })

    const refresh = async (sessionID: string, runID?: string) => {
      const [tasks, runs] = await Promise.all([
        client.task.list({ sessionID }).catch(() => undefined),
        client.workflow.list({ sessionID }).catch(() => undefined),
      ])
      if (tasks) setTasks(sessionID, [...tasks])
      if (!runs) return
      setRuns(sessionID, [...runs])
      const shown = runID ? runs.find((run) => run.id === runID) : currentRun(sessionID)
      if (!shown) return
      const detail = await client.workflow.get({ runID: shown.id }).catch(() => undefined)
      if (detail) setSteps(shown.id, [...detail.steps])
    }

    const sentence = (text: string | undefined) => (text ?? "").split("\n")[0]!.trim().replace(/\.+$/, "")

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
          toast(
            `Workflow ${run.workflow} failed: ${sentence(run.error) || "unknown error"}. /workflow retry runs it again from the failed step.`,
            "error",
            run.sessionID,
          )
        if (run.status === "paused" && previous)
          toast(
            `Workflow ${run.workflow} paused${run.reason ? `: ${sentence(run.reason)}` : ""}. /workflow resume continues it.`,
            "warning",
            run.sessionID,
          )
        if (run.status === "waiting")
          toast(run.reason ?? `Workflow ${run.workflow} is waiting for you`, "info", run.sessionID)
      }),
      context.data.on("server.connected", () => {
        const current = context.ui.router.current()
        if (current.type === "session") void refresh(root(current.sessionID))
      }),
    ]

    const view = async (sessionID: string, runID?: string) => {
      if (runID) await refresh(sessionID, runID)
      context.ui.router.navigate({ type: "plugin", name: ROUTE, data: { sessionID, ...(runID ? { runID } : {}) } })
    }

    const conversations = (sessionID: string, channelID?: string) =>
      context.ui.router.navigate({
        type: "plugin",
        name: CONVERSATIONS_ROUTE,
        data: channelID ? { sessionID, channelID } : { sessionID },
      })

    // A room created for the tree the user is viewing opens itself, so the introductions land in view.
    disposers.push(
      context.data.on("channel.created", (event) => {
        const target = roomToOpen(event.data, context.ui.router.current(), root)
        if (target) conversations(target.sessionID, target.channelID)
      }),
    )
    const openChannel = (sessionID: string, channelID: string) => conversations(sessionID, channelID)

    const pickChannel = async (sessionID: string, name: string) => {
      const list = await client.channel
        .list({ sessionID })
        .catch((error: unknown) => void toast(message(error), "error"))
      if (!list) return
      const wanted = name.trim().replace(/^#/, "").toLowerCase()
      const found = wanted ? list.find((item) => item.channel.name === wanted) : undefined
      if (found) return openChannel(sessionID, found.channel.id)
      if (wanted) {
        const created = await client.channel
          .create({ sessionID, name: wanted })
          .catch((error: unknown) => void toast(message(error), "error"))
        if (created) openChannel(sessionID, created.id)
        return
      }
      const picked = await context.ui.dialog.select({
        title: "Channels",
        options: list.map((item) => ({
          title: `#${item.channel.name}`,
          value: item.channel.id,
          description: [item.unread > 0 ? `${item.unread} unread` : "", item.channel.topic ?? ""]
            .filter(Boolean)
            .join(" · "),
        })),
      })
      if (picked) openChannel(sessionID, picked)
    }

    const runningChildren = (sessionID: string) =>
      context.data.session
        .family(sessionID)
        .filter((id) => id !== sessionID && context.data.session.status(id) === "running")

    const pickTask = async (sessionID: string) => {
      await refresh(sessionID)
      const all = orchestration.tasks[sessionID] ?? []
      const tasks = all.toReversed()
      if (tasks.length === 0) return toast("No tasks in this session", "info")
      const picked = await context.ui.dialog.select({
        title: "Tasks",
        options: tasks.map((task) => ({
          title: `${"  ".repeat(depth(task, all))}${glyph(task.status)} ${task.title}`,
          value: task.sessionID ?? "",
          description: [task.agent, task.owner, task.status].filter(Boolean).join(" · "),
          disabled: !task.sessionID,
          category: task.workflow ? "Workflow" : task.teamID ? "Team" : "Subagents",
        })),
      })
      if (picked) context.ui.router.navigate({ type: "session", sessionID: picked })
    }

    const control = async (sessionID: string, action: Control) => {
      const run = currentRun(sessionID)
      if (!run) return toast("No workflow in this session", "warning")
      if (action === "status") return view(sessionID)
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

    const open = async () => {
      const location = context.location
      const created = await client.session
        .create(location ? { location: { directory: location.directory } } : {})
        .catch((error: unknown) => void toast(message(error), "error"))
      if (!created) return
      context.ui.router.navigate({ type: "session", sessionID: created.id })
      return created.id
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

    const [agentsFocused, setAgentsFocused] = createSignal(false)
    createEffect(
      on(
        () => {
          const route = context.ui.router.current()
          return route.type === "session" ? route.sessionID : route.type
        },
        () => setAgentsFocused(false),
        { defer: true },
      ),
    )
    createEffect(() => {
      if (context.keymap.mode.current() === "modal") setAgentsFocused(false)
    })

    context.ui.router.register({
      name: ROUTE,
      render: (input) => {
        const sessionID = typeof input.data?.sessionID === "string" ? input.data.sessionID : ""
        const runID = typeof input.data?.runID === "string" ? input.data.runID : undefined
        return (
          <WorkflowPage
            context={context}
            sessionID={sessionID}
            runID={runID}
            onBack={() => context.ui.router.navigate({ type: "session", sessionID })}
          />
        )
      },
    })

    context.ui.router.register({
      name: CONVERSATIONS_ROUTE,
      render: (input) => {
        const sessionID = typeof input.data?.sessionID === "string" ? input.data.sessionID : ""
        const channelID = typeof input.data?.channelID === "string" ? input.data.channelID : undefined
        return (
          <ConversationsPage
            context={context}
            sessionID={sessionID}
            {...(channelID ? { channelID } : {})}
            onBack={() => context.ui.router.navigate({ type: "session", sessionID })}
          />
        )
      },
    })

    context.ui.slot({
      append: "session.composer.top",
      render: (props) => (
        <UnreadHint
          context={context}
          sessionID={root(props.sessionID)}
          onOpen={() => conversations(root(props.sessionID))}
        />
      ),
    })

    context.ui.slot({
      append: "session.composer.top",
      render: (props) => {
        const config = useConfig()
        return (
          <Progress
            context={context}
            sessionID={root(props.sessionID)}
            current={props.sessionID}
            style={config.data.session.agents}
            focused={agentsFocused()}
            onBlur={() => setAgentsFocused(false)}
            onOpenRun={() => view(root(props.sessionID))}
          />
        )
      },
    })

    // Child sessions have no composer, so the roster lives above the child session line.
    context.ui.slot({
      append: "session.child.top",
      render: (props) => {
        const config = useConfig()
        return (
          <Progress
            context={context}
            sessionID={root(props.sessionID)}
            current={props.sessionID}
            style={config.data.session.agents}
            focused={agentsFocused()}
            onBlur={() => setAgentsFocused(false)}
            onOpenRun={() => view(root(props.sessionID))}
          />
        )
      },
    })

    context.ui.slot({
      append: "app",
      render() {
        const config = useConfig()
        const style = () => config.data.session.agents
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

        context.keymap.layer(() => ({
          mode: "global",
          commands: [
            {
              id: "workflow.run",
              title: "Workflow",
              description:
                "Start a workflow (run <name> for one named like a control), or pause, resume, retry, cancel or show the current one",
              group: "Session",
              palette: true,
              slash: { name: "workflow", aliases: ["wf"], arguments: true },
              async run(input) {
                const parsed = parse(input ?? "")
                const current = sessionID()
                if (parsed && "control" in parsed) {
                  if (!current) return toast("No workflow in this session", "warning")
                  return control(current, parsed.control)
                }
                const id = current ?? (await open())
                if (!id) return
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
              id: "workflow.view",
              title: "Workflow graph",
              description: "Show the current workflow as a stage graph",
              group: "Session",
              palette: true,
              bind: "<leader>p",
              enabled: () => {
                const id = sessionID()
                return id !== undefined && currentRun(id) !== undefined
              },
              run() {
                const id = sessionID()
                if (id) void view(id)
              },
            },
            {
              id: "workflow.list",
              title: "Workflows",
              description: "List this session's workflow runs and open one",
              group: "Session",
              palette: true,
              slash: { name: "workflows" },
              async run() {
                const id = sessionID()
                if (!id) return toast("Open a session first", "warning")
                await refresh(id)
                const runs = orchestration.runs[id] ?? []
                if (runs.length === 0) return toast("No workflows in this session", "info")
                const picked = await context.ui.dialog.select({
                  title: "Workflows",
                  options: runs.map((run) => ({
                    title: run.workflow,
                    value: run.id,
                    description: [
                      run.status,
                      run.source,
                      clock((run.time.completed ?? Date.now()) - run.time.created),
                      run.input?.split("\n")[0]?.slice(0, 60),
                    ]
                      .filter(Boolean)
                      .join(" · "),
                  })),
                })
                if (picked) void view(id, picked)
              },
            },
            {
              id: "ultracode.toggle",
              title: "Ultracode",
              description: "Toggle ultracode for this session: plan a dynamic workflow for every substantive task",
              group: "Session",
              palette: true,
              slash: { name: "ultracode", arguments: true },
              async run(input) {
                const id = sessionID()
                if (!id) return toast("Open a session first", "warning")
                const session = context.data.session.get(id)
                const arg = (input ?? "").trim().toLowerCase()
                const current = session?.metadata?.ultracode === true
                const on = arg === "off" || arg === "high" ? false : arg === "on" ? true : !current
                const done = await context.client.session
                  .update({ sessionID: id, metadata: { ...(session?.metadata ?? {}), ultracode: on } })
                  .then(() => true)
                  .catch((error: unknown) => {
                    toast(message(error), "error")
                    return false
                  })
                if (done)
                  toast(
                    on ? "Ultracode on: each substantive task is planned as a dynamic workflow" : "Ultracode off",
                    "info",
                  )
              },
            },
            {
              id: "agents.focus",
              title: "Agents",
              description:
                "Focus the agent roster above the prompt; arrows select, enter opens, esc leaves. With the list style this opens the agent list instead",
              group: "Session",
              palette: true,
              bind: false,
              enabled: () => {
                const id = sessionID()
                if (id === undefined) return false
                if (style() === "palette")
                  return (orchestration.tasks[id] ?? []).some((task) => task.sessionID !== undefined)
                if (style() === "tree")
                  return (
                    agentTree(orchestration.tasks[id] ?? [], Date.now()).rows.length > 0 ||
                    runningChildren(id).length > 0
                  )
                return runningChildren(id).length > 0
              },
              async run() {
                const id = sessionID()
                if (!id) return
                if (style() === "palette") return void pickTask(id)
                setAgentsFocused(true)
              },
            },
            ...Array.from({ length: 9 }, (_, index) => ({
              id: `agents.open.${index + 1}`,
              title: `Open agent ${index + 1}`,
              group: "Session",
              bind: `alt+${index + 1}`,
              enabled: () => style() === "tabs" && runningChildren(sessionID() ?? "").length > index,
              run() {
                const id = sessionID()
                const child = id ? runningChildren(id)[index] : undefined
                if (child) context.ui.router.navigate({ type: "session", sessionID: child })
              },
            })),
            {
              id: "channel.open",
              title: "Channels",
              description: "Open a channel of this session tree, or create one with /channel <name>",
              group: "Session",
              palette: true,
              slash: { name: "channel", aliases: ["ch"], arguments: true },
              async run(input) {
                const id = sessionID()
                if (!id) return toast("Open a session first", "warning")
                await pickChannel(id, input ?? "")
              },
            },
            {
              id: "conversations.open",
              title: "Conversations",
              description: "Watch the channels and direct messages of this session tree",
              group: "Session",
              palette: true,
              bind: false,
              slash: { name: "conversations", aliases: ["convo"] },
              run() {
                const id = sessionID()
                if (!id) return toast("Open a session first", "warning")
                conversations(id)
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
                await pickTask(id)
              },
            },
          ],
        }))
        context.keymap.layer(() => ({ bindings: ["agents.focus", "conversations.open"] }))

        return null
      },
    })

    context.ui.slot({
      prepend: "sidebar.content",
      render: (props) => <TaskTree context={context} sessionID={root(props.sessionID)} current={props.sessionID} />,
    })

    context.ui.slot({
      prepend: "sidebar.content",
      render: (props) => (
        <ChannelList
          context={context}
          sessionID={root(props.sessionID)}
          onOpen={(channelID) => openChannel(root(props.sessionID), channelID)}
        />
      ),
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
  const all = createMemo(() => orchestration.tasks[props.sessionID] ?? [])
  const tasks = createMemo(() => visible(all()))
  const color = (status: TaskInfo["status"]) =>
    status === "running"
      ? theme.text.activity
      : status === "failed" || status === "timed_out"
        ? theme.text.feedback.error.base
        : status === "completed"
          ? theme.text.base
          : theme.text.muted
  const runColor = (status: WorkflowRun["status"]) =>
    status === "failed"
      ? theme.text.feedback.error.base
      : status === "running" || status === "queued"
        ? theme.text.activity
        : theme.text.muted

  return (
    <Show when={run() || tasks().rows.length > 0}>
      <box>
        <Show when={run()}>
          {(item) => (
            <box>
              <text fg={theme.text.muted} wrapMode="none" truncate>
                workflow · <span style={{ fg: theme.text.base }}>{item().workflow}</span>{" "}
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
          <text fg={theme.text.muted}>
            tasks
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
                paddingLeft={depth(task, all()) * 2}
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
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string")
    return error.message
  return String(error)
}
