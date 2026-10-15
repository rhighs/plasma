import { createMemo, For, Show } from "solid-js"
import { useConfig } from "../config"
import { useData } from "../context/data"
import { currentRun, orchestration } from "../context/orchestration"
import { useRoute } from "../context/route"
import { useSessionTabs } from "../context/session-tabs"
import { useTheme } from "../context/theme"
import { liveWatchers } from "../context/watch"
import { Slot } from "../plugin/render"
import { count, GLYPH, SEP, type Mark } from "./progress/format"
import { live, stages } from "./progress/pipeline"
import { tone } from "./progress/pipeline-view"
import { spinAt, useNow } from "./progress/pulse"

/** Below this width the sidebar has no columns to spend; the agent roster stays above the composer. */
export const SIDEBAR_MIN_WIDTH = 100

/** The columns the sidebar takes when it is shown. */
export const SIDEBAR_WIDTH = 34

/**
 * The left tree: this session, its agents (through the `session.tree` slot), the live run's
 * phases, live watchers, and the other open sessions. It replaces the tab strip, so the top row
 * belongs to the transcript, and it is where a session's title lives now that no strip shows it.
 */
export function SessionTree(props: { sessionID?: string; width: number }) {
  const data = useData()
  const theme = useTheme()
  const route = useRoute()
  const tabs = useSessionTabs()
  const config = useConfig()
  const animate = () => config.data.animations ?? true
  // The home route shows no session of its own, so the tree is just the open sessions there.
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
  const markOf = (mark: Mark) => (mark === "active" ? spinAt(now(), animate()) : GLYPH[mark])
  // The home route is a pending session: it shows where the next one will sit.
  const pending = createMemo(() => props.sessionID === undefined && tabs.newTab())
  const rootMark = (): Mark =>
    root() !== undefined && data.session.status(root()!) === "running" ? "active" : "pending"
  const others = createMemo(() => tabs.tabs().filter((tab) => tab.sessionID !== root()))
  const meta = createMemo(() => {
    const item = session()
    if (!item) return ""
    const tokens = item.tokens.input + item.tokens.output + item.tokens.reasoning
    return [item.cost ? `$${item.cost.toFixed(2)}` : "", tokens ? count(tokens) : ""].filter(Boolean).join(SEP)
  })
  const open = (sessionID: string | undefined) => {
    if (sessionID !== undefined) route.navigate({ type: "session", sessionID })
  }

  return (
    <>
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
        <Show when={session()}>
          <box flexDirection="row" gap={1} onMouseUp={() => open(root())}>
            <text wrapMode="none" flexShrink={0} fg={tone(theme, rootMark())}>
              {markOf(rootMark())}
            </text>
            <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.base}>
              {session()?.title ?? "session"}
            </text>
            <Show when={meta()}>
              <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                {meta()}
              </text>
            </Show>
          </box>
        </Show>

        <Show when={props.sessionID}>
          {(sessionID) => <Slot path="session.tree" input={{ sessionID: sessionID() }} />}
        </Show>

        <Show when={phases().length > 0}>
          <box marginTop={1}>
            <text wrapMode="none" fg={theme.text.muted}>
              workflow · {run()!.workflow}
            </text>
          </box>
          <For each={phases()}>
            {(stage, index) => (
              <box flexDirection="row" gap={1}>
                <text wrapMode="none" flexShrink={0} fg={tone(theme, stage.mark)}>
                  {markOf(stage.mark)}
                </text>
                <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                  {String(index() + 1)}
                </text>
                <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.base}>
                  {stage.name}
                </text>
                <Show when={stage.total > 1}>
                  <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
                    {`${stage.done}/${stage.total}`}
                  </text>
                </Show>
              </box>
            )}
          </For>
        </Show>

        <Show when={watching().length > 0}>
          <box marginTop={1}>
            <text wrapMode="none" fg={theme.text.muted}>
              watching
            </text>
          </box>
          <For each={watching()}>
            {(watch) => (
              <box flexDirection="row" gap={1}>
                <text wrapMode="none" flexShrink={0} fg={tone(theme, watch.state === "running" ? "active" : "pending")}>
                  {markOf(watch.state === "running" ? "active" : "pending")}
                </text>
                <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.base}>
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

        <Show when={others().length > 0}>
          <box marginTop={1}>
            <text wrapMode="none" fg={theme.text.muted}>
              other sessions
            </text>
          </box>
          <For each={others()}>
            {(tab) => (
              <box onMouseUp={() => open(tab.sessionID)}>
                <text wrapMode="none" truncate fg={theme.text.muted}>
                  {tab.title ?? tab.sessionID}
                </text>
              </box>
            )}
          </For>
        </Show>
      </box>
    </>
  )
}
