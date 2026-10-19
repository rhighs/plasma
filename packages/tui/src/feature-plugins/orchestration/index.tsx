import type { TaskInfo } from "@supercode/client"
import { Plugin } from "@supercode/plugin/tui"
import { useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, on, Show } from "solid-js"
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
import { SIDEBAR_MIN_WIDTH } from "../../component/session-tree"
import { Progress, ROUTE, WorkflowPage } from "./view"
import { UnreadHint } from "./channel"
import { CONVERSATIONS_ROUTE, ConversationsPage } from "./conversations"
import { closeWorkflowPanel, PANEL, WorkflowPanel, WorkflowPanelControl } from "./panel"
import { saveWorkflow, startWorkflow } from "./actions"
import { openWorkflowLauncher } from "./dialog-workflow"

const _FINISHED_SHOWN = 5
const CONTROL = ["pause", "resume", "retry", "cancel", "status"] as const
type Control = (typeof CONTROL)[number]

import { liveWatchers, lostWatchers, markLostWatchers, upsertWatch, watchSessions } from "../../context/watch"

const _TERMINAL = new Set<TaskInfo["status"]>(["completed", "failed", "cancelled", "timed_out"])

export const glyph = (status: TaskInfo["status"]) =>
  ({
    pending: "○",
    ready: "○",
    blocked: "○",
    running: "◐",
    waiting: "○",
    completed: "✓",
    failed: "×",
    cancelled: "×",
    timed_out: "×",
  })[status]

/** Tasks nest under the task whose session started them; parallel workflow branches (a `/` in the step ID) indent once more. */
export const depth = (task: TaskInfo, tasks: readonly TaskInfo[]): number => {
  const parent = tasks.find((item) => item.sessionID === task.parentID)
  return (parent ? depth(parent, tasks) + 1 : 0) + (task.workflow?.stepID.includes("/") ? 1 : 0)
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
      context.data.on("session.watch.started", (event) => upsertWatch(event.data.watch)),
      context.data.on("session.watch.updated", (event) => upsertWatch(event.data.watch)),
      context.data.on("workflow.step.updated", (event) => upsertStep(event.data.step)),
      context.data.on("workflow.run.updated", (event) => {
        const run = event.data.run
        const previous = orchestration.runs[run.sessionID]?.find((item) => item.id === run.id)
        upsertRun(run)
        if (previous?.status === run.status) return
        if (run.status === "completed") toast(`Workflow ${run.workflow} completed`, "success", run.sessionID)
        if (run.status === "failed")
          toast(`Workflow ${run.workflow} failed: ${sentence(run.error) || "unknown error"}.`, "error", run.sessionID)
        if (run.status === "paused" && previous)
          toast(
            `Workflow ${run.workflow} paused${run.reason ? `: ${sentence(run.reason)}` : ""}.`,
            "warning",
            run.sessionID,
          )
        if (run.status === "waiting")
          toast(run.reason ?? `Workflow ${run.workflow} is waiting for you`, "info", run.sessionID)
      }),
      context.data.on("server.connected", () => {
        watchSessions().forEach((id) =>
          context.client.watch
            .list({ sessionID: id })
            .then((held) =>
              markLostWatchers(
                id,
                held.map((watch) => watch.id),
              ),
            )
            .catch(() => undefined),
        )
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

    /** The session's dynamic run with a script on disk, if any: the only run save applies to. */
    const savable = (sessionID: string) =>
      (orchestration.runs[sessionID] ?? []).find((run) => run.source === "dynamic" && run.path !== undefined)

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
            onOpenRun={(id, run) => void view(id, run)}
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

    // The optional side panel: read-only projection of the session's workflow run.
    context.ui.slot({
      append: "session.panel",
      render: (input) => (
        <Show when={input.name === PANEL}>
          <WorkflowPanel
            context={context}
            sessionID={input.sessionID}
            input={input}
            onClose={() => closeWorkflowPanel(context)}
          />
        </Show>
      ),
    })

    // Owns the panel preference, auto-open and toggle; mounts outside any panel.
    context.ui.slot({
      append: "app",
      render: () => <WorkflowPanelControl context={context} onSync={(sessionID) => refresh(sessionID)} />,
    })

    context.ui.slot({
      append: "session.composer.top",
      render: (props) => <WatcherLine context={context} sessionID={root(props.sessionID)} />,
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
        const dims = useTerminalDimensions()
        const inSidebar = () => config.data.session.agents === "tree" && dims().width >= SIDEBAR_MIN_WIDTH
        return (
          <Show when={!inSidebar()}>
            <Progress
              context={context}
              sessionID={root(props.sessionID)}
              current={props.sessionID}
              style={config.data.session.agents}
              focused={agentsFocused()}
              onBlur={() => setAgentsFocused(false)}
              onOpenRun={() => view(root(props.sessionID))}
            />
          </Show>
        )
      },
    })

    // The sidebar hosts the tree style: one tree on screen, not the same rows twice.
    context.ui.slot({
      append: "session.tree",
      render: (props) => {
        const config = useConfig()
        const dims = useTerminalDimensions()
        const inSidebar = () => config.data.session.agents === "tree" && dims().width >= SIDEBAR_MIN_WIDTH
        return (
          <Show when={inSidebar()}>
            <Progress
              context={context}
              sessionID={root(props.sessionID)}
              current={props.sessionID}
              style="tree"
              focused={agentsFocused()}
              onBlur={() => setAgentsFocused(false)}
              onOpenRun={() => view(root(props.sessionID))}
            />
          </Show>
        )
      },
    })

    // Child sessions have no composer, so the roster lives above the child session line.
    context.ui.slot({
      append: "session.child.top",
      render: (props) => {
        const config = useConfig()
        const dims = useTerminalDimensions()
        const inSidebar = () => config.data.session.agents === "tree" && dims().width >= SIDEBAR_MIN_WIDTH
        return (
          <Show when={!inSidebar()}>
            <Progress
              context={context}
              sessionID={root(props.sessionID)}
              current={props.sessionID}
              style={config.data.session.agents}
              focused={agentsFocused()}
              onBlur={() => setAgentsFocused(false)}
              onOpenRun={() => view(root(props.sessionID))}
            />
          </Show>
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
                "Open the workflow picker, run <name> directly, or pause, resume, retry, cancel or show the current one",
              group: "Session",
              palette: true,
              async run(input) {
                const parsed = parse(input ?? "")
                const current = sessionID()
                if (parsed && "control" in parsed) {
                  if (!current) return toast("No workflow in this session", "warning")
                  return control(current, parsed.control)
                }
                const id = current ?? (await open())
                if (!id) return
                if (parsed) return void startWorkflow(context, id, parsed.workflow, parsed.input)
                openWorkflowLauncher({
                  context,
                  sessionID: id,
                  onOpenRun: (session, run) => view(session, run),
                })
              },
            },
            {
              id: "workflow.save",
              title: "Save workflow script",
              description: "Save this session's dynamic workflow script as a named workflow in the project or globally",
              group: "Session",
              palette: true,
              enabled: () => {
                const id = sessionID()
                return id !== undefined && savable(id) !== undefined
              },
              run() {
                const id = sessionID()
                const run = id ? savable(id) : undefined
                if (run) void saveWorkflow(context, run)
              },
            },
            {
              id: "workflow.view",
              title: "Workflow run",
              description: "Walk the current workflow's phases and steps and open a step's session",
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
              id: "session.watch",
              title: "Watch a command",
              description:
                "Supervise a long-running command and queue its matching output into this session; list and stop with /watch list and /watch stop",
              group: "Session",
              palette: true,
              slash: { name: "watch", arguments: true, aliases: ["watchers"] },
              async run(input) {
                const id = sessionID()
                if (!id) return toast("Open a session first", "warning")
                const args = (input ?? "").trim()
                if (!args || args === "list") {
                  const watches = await context.client.watch.list({ sessionID: id }).catch(() => [])
                  const live = watches.filter((watch) => watch.state !== "stopped")
                  if (live.length === 0) return toast("No watchers in this session", "info")
                  return toast(
                    live
                      .map((watch) => `${watch.id} · ${watch.state} · ${watch.matched} lines · ${watch.command}`)
                      .join("\n"),
                    "info",
                  )
                }
                if (args === "stop" || args.startsWith("stop ")) {
                  const target = args.slice(4).trim()
                  const watches = await context.client.watch.list({ sessionID: id }).catch(() => [])
                  const live = watches.filter((watch) => watch.state !== "stopped")
                  const picked = target
                    ? live.find((watch) => watch.id === target || watch.id.startsWith(target))
                    : live.at(-1)
                  if (!picked) return toast("No watcher to stop", "warning")
                  const stopped = await context.client.watch
                    .stop({ watchID: picked.id })
                    .catch((error: unknown) => toast(message(error), "error"))
                  if (stopped) toast(`Stopped watch ${stopped.id}`, "info")
                  return
                }
                // "/watch --pattern <re> -- <command>" narrows the lines that reach the session.
                const matched = args.match(/^--pattern(?:\s+|=)(\S+)\s+(?:--\s+)?(.+)$/s)
                const command = (matched?.[2] ?? args).trim()
                const started = await context.client.watch
                  .start({
                    sessionID: id,
                    command,
                    ...(matched?.[1] ? { pattern: matched[1] } : {}),
                  })
                  .catch((error: unknown) => toast(message(error), "error"))
                if (!started) return
                upsertWatch(started)
                toast(`Watching ${started.command}`, "info")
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

    return () => {
      for (const dispose of disposers) dispose()
    }
  },
})

/** One muted line while watchers are live: what is watching and how much it has fed in. */
function WatcherLine(props: { context: Plugin.Context; sessionID: string }) {
  const theme = props.context.theme
  const live = createMemo(() => liveWatchers(props.sessionID))
  const lost = createMemo(() => lostWatchers(props.sessionID))
  return (
    <>
      <Show when={live().length > 0}>
        <text fg={theme.text.muted} wrapMode="none" truncate>
          {live()
            .map(
              (watch) =>
                `${watch.state === "paused" ? "paused" : "watching"} ${watch.command.split("\n")[0]} · ${watch.injections}`,
            )
            .join(" · ")}
        </text>
      </Show>
      <Show when={lost().length > 0}>
        <text fg={theme.text.feedback.warning.base} wrapMode="none" truncate>
          {lost()
            .map((watch) => `watcher lost on restart: ${watch.command.split("\n")[0]}`)
            .join(" · ")}
        </text>
      </Show>
    </>
  )
}

function message(error: unknown) {
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string")
    return error.message
  return String(error)
}
