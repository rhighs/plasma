import { createMemo, createSignal, For, Show } from "solid-js"
import { useConfig } from "../config"
import { useClient } from "../context/client"
import { useData } from "../context/data"
import { Keymap } from "../context/keymap"
import { currentRun, orchestration } from "../context/orchestration"
import { useRoute } from "../context/route"
import { useSessionTabs } from "../context/session-tabs"
import { useStorage } from "../context/storage"
import { useTheme } from "../context/theme"
import { liveWatchers, lostWatchers } from "../context/watch"
import { Slot } from "../plugin/render"
import { EmptyBorder } from "../ui/border"
import { useToast } from "../ui/toast"
import { Locale } from "../util/locale"
import { errorMessage } from "../util/error"
import { stringWidth } from "../util/string-width"
import { ago, count, formatCost, GLYPH, SEP, type Mark } from "./progress/format"
import { live, stages, type Stage } from "./progress/pipeline"
import { tone } from "./progress/pipeline-view"
import { spinAt, useNow } from "./progress/pulse"
import { harnessSessionLabel } from "../routes/session/harness-status"

/** Below this width the sidebar has no columns to spend; the agent roster stays above the composer. */
export const SIDEBAR_MIN_WIDTH = 100

/** The columns the sidebar takes before anyone drags it. */
export const SIDEBAR_WIDTH = 34

/** A drag can make the sidebar narrow, but not narrower than its glyphs and titles read. */
export const SIDEBAR_MIN_COLUMNS = 22

/** Columns the transcript keeps whatever the sidebar asks for. */
export const SIDEBAR_CONTENT_RESERVE = 48

export const clampSidebarWidth = (width: number, total: number) =>
  Math.max(SIDEBAR_MIN_COLUMNS, Math.min(width, Math.max(SIDEBAR_MIN_COLUMNS, total - SIDEBAR_CONTENT_RESERVE)))

/**
 * The left tree: every open session, the session on screen expanded into its agents, its live run's
 * phases and its watchers, and the other sessions with their running children. It replaces the tab
 * strip, so the top row belongs to the transcript, and it is where a session's title lives now that
 * no strip shows it.
 *
 * Every row reports its own state instead of only marking the one on screen: the glyph is the last
 * outcome, and the right column says how long ago the session last moved and what it has spent.
 */
export function SessionTree(props: { sessionID?: string; width: number; resizing?: () => boolean }) {
  const data = useData()
  const theme = useTheme()
  const route = useRoute()
  const client = useClient()
  const toast = useToast()
  const tabs = useSessionTabs()
  const config = useConfig()
  const shortcuts = Keymap.useShortcuts()
  const animate = () => config.data.animations ?? true
  const root = createMemo(() => (props.sessionID === undefined ? undefined : data.session.root(props.sessionID)))
  const _session = createMemo(() => (root() === undefined ? undefined : data.session.get(root()!)))
  const tasks = createMemo(() => (root() === undefined ? [] : (orchestration.tasks[root()!] ?? [])))
  const watching = createMemo(() => (root() === undefined ? [] : liveWatchers(root()!)))
  const lostRows = createMemo(() => (root() === undefined ? [] : lostWatchers(root()!)))
  const run = createMemo(() => {
    const item = root() === undefined ? undefined : currentRun(root()!)
    return item && live(item) ? item : undefined
  })
  const phases = createMemo(() => {
    const item = run()
    return item ? stages(item, orchestration.steps[item.id] ?? [], tasks()) : []
  })
  const [layout, updateLayout] = useStorage().store<{ tree?: Record<string, boolean> }>("layout", { initial: {} })
  const isOpen = (key: string, fallback: boolean) => layout.tree?.[key] ?? fallback
  const toggle = (key: string, fallback: boolean) =>
    void updateLayout((draft) => {
      draft.tree = { ...(draft.tree ?? {}), [key]: !isOpen(key, fallback) }
    })
  const stepMark = (state: Stage["units"][number]["state"]): Mark => {
    if (state === "running" || state === "waiting") return "active"
    if (state === "completed") return "done"
    if (state === "failed" || state === "cancelled" || state === "interrupted") return "failed"
    return "pending"
  }
  const markOf = (mark: Mark) => (mark === "active" ? spinAt(now(), animate()) : GLYPH[mark])
  // A row reports what the session last did: running now, or how its last run ended. A session that
  // has not finished a run yet has nothing to report and stays pending.
  const markFor = (id: string): Mark => {
    if (data.session.status(id) === "running") return "active"
    const outcome = data.session.get(id)?.outcome
    if (outcome === "succeeded") return "done"
    if (outcome === "failed" || outcome === "interrupted") return "failed"
    return "pending"
  }
  const phaseMark = (): Mark => {
    const list = phases()
    if (list.some((stage) => stage.mark === "active")) return "active"
    if (list.some((stage) => stage.mark === "failed")) return "failed"
    return list.length > 0 && list.every((stage) => stage.mark === "done") ? "done" : "pending"
  }
  // The home route is a pending session: it shows where the next one will sit.
  const pending = createMemo(() => props.sessionID === undefined && tabs.newTab())
  // Titles read from the start and give up their tail: a middle ellipsis hides what a session is.
  const fits = (text: string, room: number) => Locale.truncateWidth(text, Math.max(4, room))
  const [confirming, setConfirming] = createSignal(false)
  const remove = () => {
    const id = props.sessionID
    if (id === undefined) return
    if (!confirming()) return setConfirming(true)
    setConfirming(false)
    void client.api.session.remove({ sessionID: id }).catch((error: unknown) => {
      toast.show({ message: `Failed to delete the session: ${errorMessage(error)}`, variant: "error" })
    })
  }
  // One tree, roots at the top level. The order is the order the sessions were opened in: where you
  // are is a selection, not a move.
  const sessions = createMemo(() => {
    const current = root()
    const titles = new Map(tabs.tabs().map((tab) => [tab.sessionID, tab.title]))
    const open = tabs
      .tabs()
      .map((tab) => tab.sessionID)
      .filter((id) => data.session.root(id) !== current)
    const ids = current !== undefined && !open.includes(current) ? [...open, current] : open
    return ids.map((id) => ({
      id,
      current: id === current,
      title: data.session.get(id)?.title ?? titles.get(id) ?? "session",
    }))
  })
  /** Every session the tree is responsible for: the open ones and the agents under them. */
  const family = createMemo(() => {
    const ids = new Set<string>()
    for (const item of sessions()) for (const id of data.session.family(item.id)) ids.add(id)
    return [...ids]
  })
  const running = createMemo(() => family().filter((id) => data.session.status(id) === "running").length)
  // Anything running needs the clock: a spinner frame, an agent's elapsed, how long ago a row moved.
  const now = useNow(() => running() > 0 || run() !== undefined || watching().length > 0)
  const counts = createMemo(() =>
    [sessions().length === 0 ? "" : `${sessions().length} open`, running() > 0 ? `${running()} running` : ""]
      .filter(Boolean)
      .join(SEP),
  )
  // What the tree has cost and spent. Zero shows nothing: a cost nobody computed is not a $0.00.
  const totals = createMemo(() => {
    let tokens = 0
    let cost = 0
    for (const id of family()) {
      const info = data.session.get(id)
      if (!info) continue
      tokens += info.tokens.input + info.tokens.output + info.tokens.reasoning
      cost += info.cost
    }
    return [tokens ? count(tokens) : "", formatCost(cost)].filter(Boolean).join(SEP)
  })
  const children = (id: string) =>
    data.session
      .family(id)
      .filter((child) => child !== id && data.session.status(child) === "running")
      .map((child) => ({ id: child, title: data.session.get(child)?.title ?? "session" }))
  const open = (sessionID: string | undefined) => {
    // A drag that ends over a row must resize, not navigate.
    if (props.resizing?.() || sessionID === undefined) return
    route.navigate({ type: "session", sessionID })
  }
  // The sidebar's own actions carry the keys that do the same thing from the keyboard, so the tree
  // and the keyboard are one surface rather than two.
  const keyFor = (id: string, fallback: string) => shortcuts.get(id) ?? fallback
  const rule = (
    <box
      height={1}
      flexShrink={0}
      marginTop={1}
      border={["top"]}
      borderColor={theme.border.base}
      customBorderChars={{ ...EmptyBorder, horizontal: "─" }}
    />
  )

  return (
    <box
      width={props.width}
      height="100%"
      flexShrink={0}
      flexDirection="column"
      border={["right"]}
      borderColor={theme.border.base}
      paddingLeft={1}
      paddingRight={1}
    >
      <box height={1} flexDirection="row" gap={1}>
        <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
          sessions
        </text>
        <box flexGrow={1} minWidth={0} />
        <Show when={counts()}>
          <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
            {counts()}
          </text>
        </Show>
      </box>
      <Show when={pending()}>
        <box flexDirection="row" gap={1}>
          <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
            {GLYPH.pending}
          </text>
          <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.base}>
            New session
          </text>
        </box>
      </Show>
      <For each={sessions()}>
        {(item) => (
          <>
            <SessionRow
              id={item.id}
              current={item.current}
              title={item.title}
              width={props.width}
              state={markFor(item.id)}
              glyph={markOf(markFor(item.id))}
              now={now}
              onOpen={() => open(item.id)}
            />

            <Show when={item.current}>
              {/* The session on screen expands: its agents, its run's phases, its watchers. */}
              <Slot path="session.tree" input={{ sessionID: item.id }} />
              <Show when={run()}>
                {(item) => (
                  <box
                    height={1}
                    flexDirection="row"
                    gap={1}
                    marginLeft={2}
                    onMouseUp={() => toggle(`run:${item().id}`, true)}
                  >
                    <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                      {isOpen(`run:${item().id}`, true) ? "▾" : "▸"}
                    </text>
                    <text wrapMode="none" flexShrink={0} fg={tone(theme, phaseMark())}>
                      {markOf(phaseMark())}
                    </text>
                    <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.base}>
                      {item().workflow}
                    </text>
                    <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                      {`${phases().filter((stage) => stage.mark === "done").length}/${phases().length}`}
                    </text>
                  </box>
                )}
              </Show>
              <Show when={run() === undefined || isOpen(`run:${run()!.id}`, true)}>
                <For each={phases()}>
                  {(stage, index) => (
                    <>
                      <box
                        height={1}
                        flexDirection="row"
                        gap={1}
                        marginLeft={4}
                        onMouseUp={() => toggle(`phase:${stage.key}`, false)}
                      >
                        <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                          {isOpen(`phase:${stage.key}`, false) ? "▾" : "▸"}
                        </text>
                        <text wrapMode="none" flexShrink={0} fg={tone(theme, stage.mark)}>
                          {markOf(stage.mark)}
                        </text>
                        <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
                          {`${index() + 1} ${stage.name}`}
                        </text>
                        <Show when={stage.total >= 1 || stage.tasks.length > 0}>
                          <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                            {stage.tasks.length > stage.total
                              ? `${stage.tasks.length} agents`
                              : `${stage.done}/${stage.total}`}
                          </text>
                        </Show>
                      </box>
                      <Show when={isOpen(`phase:${stage.key}`, false)}>
                        <For each={stage.units}>
                          {(unit) => (
                            <box height={1} flexDirection="row" gap={1} marginLeft={6}>
                              <text wrapMode="none" flexShrink={0} fg={tone(theme, stepMark(unit.state))}>
                                {markOf(stepMark(unit.state))}
                              </text>
                              <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
                                {fits(unit.title, props.width - 12)}
                              </text>
                            </box>
                          )}
                        </For>
                      </Show>
                    </>
                  )}
                </For>
              </Show>
              <For each={watching()}>
                {(watch) => (
                  <box flexDirection="row" gap={1} marginLeft={2}>
                    <text
                      wrapMode="none"
                      flexShrink={0}
                      fg={tone(theme, watch.state === "running" ? "active" : "pending")}
                    >
                      {markOf(watch.state === "running" ? "active" : "pending")}
                    </text>
                    <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
                      {watch.command.split("\n")[0]}
                    </text>
                    <Show when={watch.injections > 0}>
                      <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                        {String(watch.injections)}
                      </text>
                    </Show>
                  </box>
                )}
              </For>
              <For each={lostRows()}>
                {(watch) => (
                  <box flexDirection="row" gap={1} marginLeft={2}>
                    <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.feedback.warning.base}>
                      {`lost on restart: ${watch.command.split("\n")[0]}`}
                    </text>
                  </box>
                )}
              </For>
            </Show>

            <Show when={!item.current}>
              <For each={children(item.id)}>
                {(child, index) => (
                  <ChildRow
                    id={child.id}
                    title={child.title}
                    width={props.width}
                    last={index() === children(item.id).length - 1}
                    glyph={markOf("active")}
                    now={now}
                    onOpen={() => open(child.id)}
                  />
                )}
              </For>
            </Show>
          </>
        )}
      </For>

      {/* The tree's own numbers and its two actions sit at the foot of the panel, where a sidebar
          reads them as a status line rather than as more rows to scan. */}
      <box flexGrow={1} minHeight={0} />
      <box flexShrink={0} flexDirection="column">
        {rule}
        <Show when={totals()}>
          <box height={1} flexDirection="row" gap={1}>
            <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
              total
            </text>
            <box flexGrow={1} minWidth={0} />
            <text wrapMode="none" flexShrink={0} fg={theme.text.base}>
              {totals()}
            </text>
          </box>
        </Show>
        <box height={1} flexDirection="row" gap={1} onMouseUp={() => tabs.add()}>
          <text wrapMode="none" flexShrink={0} fg={theme.text.formfield.selected}>
            +
          </text>
          <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
            new session
          </text>
          <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
            {keyFor("session.new", "/new")}
          </text>
        </box>
        <Show when={props.sessionID}>
          <box height={1} flexDirection="row" gap={1} onMouseUp={remove}>
            <text wrapMode="none" flexShrink={0} fg={theme.text.feedback.error.base}>
              ✕
            </text>
            <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
              {confirming() ? "press again to confirm" : "delete session"}
            </text>
            <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
              {keyFor("session.delete", "")}
            </text>
          </box>
        </Show>
      </box>
    </box>
  )
}

/** One open session: its last outcome, its title, and what it last did and spent. */
function SessionRow(props: {
  id: string
  current: boolean
  title: string
  width: number
  state: Mark
  glyph: string
  now: () => number
  onOpen: () => void
}) {
  const data = useData()
  const theme = useTheme()
  const meta = createMemo(() => usage(data.session.get(props.id), props.now()))
  const harness = createMemo(() => harnessSessionLabel(data.session.get(props.id) ?? {}))
  return (
    <box height={1} flexDirection="row" gap={1} onMouseUp={props.onOpen}>
      <text wrapMode="none" flexShrink={0} fg={props.current ? theme.text.formfield.selected : theme.text.muted}>
        {props.current ? "▸" : " "}
      </text>
      <text wrapMode="none" flexShrink={0} fg={tone(theme, props.state)}>
        {props.glyph}
      </text>
      <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={props.current ? theme.text.base : theme.text.muted}>
        {Locale.truncateWidth(
          props.title,
          Math.max(
            4,
            props.width - 7 - (meta() ? stringWidth(meta()) + 1 : 0) - (harness() ? stringWidth(harness()!) + 1 : 0),
          ),
        )}
      </text>
      <Show when={harness()}>
        <text wrapMode="none" flexShrink={0} fg={theme.text.identity}>
          {harness()}
        </text>
      </Show>
      <Show when={meta()}>
        <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
          {meta()}
        </text>
      </Show>
    </box>
  )
}

/** A running agent nested under its parent session. */
function ChildRow(props: {
  id: string
  title: string
  width: number
  last: boolean
  glyph: string
  now: () => number
  onOpen: () => void
}) {
  const data = useData()
  const theme = useTheme()
  const meta = createMemo(() => usage(data.session.get(props.id), props.now()))
  const harness = createMemo(() => harnessSessionLabel(data.session.get(props.id) ?? {}))
  return (
    <box height={1} flexDirection="row" gap={1} marginLeft={2} onMouseUp={props.onOpen}>
      <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
        {props.last ? "└──" : "├──"}
      </text>
      <text wrapMode="none" flexShrink={0} fg={tone(theme, "active")}>
        {props.glyph}
      </text>
      <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
        {Locale.truncateWidth(
          props.title,
          Math.max(
            4,
            props.width - 11 - (meta() ? stringWidth(meta()) + 1 : 0) - (harness() ? stringWidth(harness()!) + 1 : 0),
          ),
        )}
      </text>
      <Show when={harness()}>
        <text wrapMode="none" flexShrink={0} fg={theme.text.identity}>
          {harness()}
        </text>
      </Show>
      <Show when={meta()}>
        <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
          {meta()}
        </text>
      </Show>
    </box>
  )
}

/** How long ago a session last moved and how much work it has behind it. */
function usage(
  info:
    | {
        tokens: { input: number; output: number; reasoning: number }
        time: { updated: number }
      }
    | undefined,
  now: number,
) {
  if (!info) return ""
  const tokens = info.tokens.input + info.tokens.output + info.tokens.reasoning
  return [ago(info.time.updated, now), tokens ? count(tokens) : ""].filter(Boolean).join(SEP)
}
