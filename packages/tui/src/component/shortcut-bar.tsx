import { createMemo, createSignal, For, Show } from "solid-js"
import { useData } from "../context/data"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { Locale } from "../util/locale"
import { PRIMARY_SURFACES, resolveShortcutSurfaces } from "../util/shortcuts"
import { stringWidth } from "../util/string-width"

/** The gap between two buttons, so a row of `key label` pairs reads as separate controls. */
const GAP = 2

/** Buttons the title has to leave room for; below that the buttons take the row and the title goes. */
const BESIDE_TITLE = 3

/** Columns the title may take before it costs more than it reads. */
const TITLE_ROOM = 36

/** Below this the row has nothing worth a line and gives it back to the transcript. */
const MIN_WIDTH = 24

type Button = ReturnType<typeof resolveShortcutSurfaces>[number]

/**
 * The row above the transcript: what this session is on the left, and the actions a session screen
 * is asked for most on the right, each one a button that carries its own key. The sidebar holds
 * every open session; this row only carries what acts on the work in front of you.
 *
 * The buttons are the row's job, so the title is the part that gives way: it stays while at least
 * a few buttons still fit beside it, and the buttons then drop from the tail as the pane narrows.
 */
export function ShortcutBar(props: { sessionID?: string; width: number }) {
  const theme = useTheme()
  const data = useData()
  const keymap = Keymap.use()
  const shortcuts = Keymap.useShortcuts()
  const [hovered, setHovered] = createSignal("")
  const title = createMemo(() => (props.sessionID ? (data.session.get(props.sessionID)?.title ?? "") : ""))
  const label = (item: Button) => `${item.key} ${item.label}`
  const actions = createMemo(() => resolveShortcutSurfaces(PRIMARY_SURFACES, shortcuts))
  const fit = (limit: number) => {
    const shown: Button[] = []
    let used = 0
    for (const item of actions()) {
      const next = used + (shown.length ? GAP : 0) + stringWidth(label(item))
      if (next > limit) break
      used = next
      shown.push(item)
    }
    return shown
  }
  const room = () => Math.max(0, props.width - 1)
  const titleRoom = () => Math.min(stringWidth(title()), TITLE_ROOM)
  const besideTitle = () => fit(room() - titleRoom() - GAP)
  // The buttons are the row's job, so the title is the part that gives way — but only to buttons
  // that exist: while the keymap has fewer than the title leaves room for, the title still reads.
  const showTitle = () =>
    title() !== "" && (actions().length <= BESIDE_TITLE || besideTitle().length >= BESIDE_TITLE)
  const buttons = () => (showTitle() ? besideTitle() : fit(room()))
  // The row is reserved once the pane is wide enough, even before the commands register: a header
  // that appears late would move the transcript under the reader.
  return (
    <Show when={props.width >= MIN_WIDTH}>
      <box height={1} width={props.width} flexShrink={0} flexDirection="row" gap={GAP}>
        <Show when={showTitle()}>
          <text wrapMode="none" truncate flexShrink={1} minWidth={0} fg={theme.text.base}>
            {Locale.truncateWidth(title(), titleRoom())}
          </text>
        </Show>
        <box flexGrow={1} minWidth={0} />
        <For each={buttons()}>
          {(item) => (
            <box
              id={`shortcut-${item.id}`}
              flexShrink={0}
              onMouseUp={() => keymap.dispatch(item.id)}
              onMouseOver={() => setHovered(item.id)}
              onMouseOut={() => setHovered("")}
            >
              <text wrapMode="none" fg={theme.text.action.secondary.base}>
                <span style={{ fg: theme.text.muted }}>{item.key}</span>
                <span
                  style={{
                    fg: hovered() === item.id ? theme.text.action.secondary.hovered : theme.text.action.secondary.base,
                  }}
                >
                  {` ${item.label}`}
                </span>
              </text>
            </box>
          )}
        </For>
      </box>
    </Show>
  )
}
