import { createMemo, createSignal, For, Show } from "solid-js"
import { useConfig } from "../config"
import { useClient } from "../context/client"
import { useData } from "../context/data"
import { currentRun, orchestration } from "../context/orchestration"
import { useRoute } from "../context/route"
import { useSessionTabs } from "../context/session-tabs"
import { useStorage } from "../context/storage"
import { useTheme } from "../context/theme"
import { liveWatchers } from "../context/watch"
import { Slot } from "../plugin/render"
import { useToast } from "../ui/toast"
import { Locale } from "../util/locale"
import { errorMessage } from "../util/error"
import { stringWidth } from "../util/string-width"
import { count, GLYPH, SEP, type Mark } from "./progress/format"
import { live, stages, type Stage } from "./progress/pipeline"
import { tone } from "./progress/pipeline-view"
import { spinAt, useNow } from "./progress/pulse"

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
 */
export function SessionTree(props: { sessionID?: string; width: number; resizing?: () => boolean }) {
  const data = useData()
  const theme = useTheme()
  const route = useRoute()
  const client = useClient()
  const toast = useToast()
  const tabs = useSessionTabs()
  const config = useConfig()
  const animate = () => config.data.animations ?? true
  const root = createMemo(() => (props.sessionID === undefined ? undefined : data.session.root(props.sessionID)))
  const session = createMemo(() => (root() === undefined ? undefined : data.session.get(root()!)))
  const tasks = createMemo(() => (root() === undefined ? [] : (orchestration.tasks[root()!] ?? [])))
  const watching = createMemo(() => (root() === undefined ? [] : liveWatchers(root()!)))
  const run = createMemo(() => {
    const item = root() === undefined ? undefined : currentRun(root()!)
    return item && live(item) ? item : undefined
  })
  const phases = createMemo(() => {
    const item = run()
    return item ? stages(item, orchestration.steps[item.id] ?? [], tasks()) : []
  })
  const ticking = createMemo(
    () =>
      watching().length > 0 ||
      run() !== undefined ||
      (root() !== undefined && data.session.status(root()!) === "running"),
  )
  const now = useNow(ticking)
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
  const markFor = (id: string): Mark => (data.session.status(id) === "running" ? "active" : "pending")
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
  const meta = createMemo(() => {
    const item = session()
    if (!item) return ""
    const tokens = item.tokens.input + item.tokens.output + item.tokens.reasoning
    return [item.cost ? `$${item.cost.toFixed(2)}` : "", tokens ? count(tokens) : ""].filter(Boolean).join(SEP)
  })
  // One tree, roots at the top level. The order is the order the sessions were opened in: where you
  // are is a selection, not a move.
  const sessions = createMemo(() => {
    const current = root()
    const titles = new Map(tabs.tabs().map((tab) => [tab.sessionID, tab.title]))
    const open = tabs.tabs()
      .map((tab) => tab.sessionID)
      .filter((id) => data.session.root(id) !== current)
    const ids = current !== undefined && !open.includes(current) ? [...open, current] : open
    return ids.map((id) => ({
      id,
      current: id === current,
      title: data.session.get(id)?.title ?? titles.get(id) ?? "session",
    }))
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
  const childRow = (title: string, mark: Mark, sessionID?: string) => (
    <box height={1} flexDirection="row" gap={1} marginLeft={2} onMouseUp={() => open(sessionID)}>
      <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
        {"└──"}
      </text>
      <text wrapMode="none" flexShrink={0} fg={tone(theme, mark)}>
        {markOf(mark)}
      </text>
      <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
        {fits(title, props.width - 12)}
      </text>
    </box>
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
      <text wrapMode="none" fg={theme.text.muted}>
        sessions
      </text>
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
            <box height={1} flexDirection="row" gap={1} onMouseUp={() => open(item.id)}>
              <text
                wrapMode="none"
                flexShrink={0}
                fg={item.current ? theme.text.formfield.selected : theme.text.muted}
              >
                {item.current ? "▸" : " "}
              </text>
              <text wrapMode="none" flexShrink={0} fg={tone(theme, markFor(item.id))}>
                {markOf(markFor(item.id))}
              </text>
              <text
                wrapMode="none"
                truncate
                flexGrow={1}
                minWidth={0}
                fg={item.current ? theme.text.base : theme.text.muted}
              >
                {fits(item.title, props.width - 7 - (item.current && meta() ? stringWidth(meta()) + 1 : 0))}
              </text>
              <Show when={item.current && meta()}>
                <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                  {meta()}
                </text>
              </Show>
            </box>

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
                        <Show when={stage.total >= 1}>
                          <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                            {`${stage.done}/${stage.total}`}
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
            </Show>

            <Show when={!item.current}>
              <For each={children(item.id)}>{(child) => childRow(child.title, "active", child.id)}</For>
            </Show>
          </>
        )}
      </For>

      <box marginTop={1}>
        <box height={1} flexDirection="row" gap={1} onMouseUp={() => tabs.add()}>
          <text wrapMode="none" flexShrink={0} fg={theme.text.formfield.selected}>
            +
          </text>
          <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.muted}>
            new session
          </text>
          <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
            /new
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
          </box>
        </Show>
      </box>

    </box>
  )
}

