import {
  BoxRenderable,
  CliRenderEvents,
  RGBA,
  ScrollBoxRenderable,
  TextAttributes,
  type MouseEvent,
} from "@opentui/core"
import {
  For,
  Match,
  Show,
  Switch,
  createComputed,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  untrack,
} from "solid-js"
import { Portal, useRenderer, useTerminalDimensions } from "@opentui/solid"
import { useConfig } from "../config"
import { useSessionTabs } from "../context/session-tabs"
import { useData } from "../context/data"
import { copyNotice, useClipboard } from "../context/clipboard"
import { useTheme } from "../context/theme"
import {
  adaptiveSessionTabLayout,
  moveSessionTab,
  NEW_SESSION_TAB_TITLE,
  sessionTabComplete,
  sessionTabDetail,
  sessionTabNeedsYou,
  sessionTabNeedsYouCompact,
  sessionTabNeedsYouLabel,
  seedSessionTabMotion,
  sessionTabOverflowWidth,
  type SessionTab,
  type SessionTabUnread,
} from "../context/session-tabs-model"
import { createAnimatable, spring, tween } from "../ui/animation"
import { Locale } from "../util/locale"
import { stringWidth } from "../util/string-width"
import { tint } from "../theme/color"
import { projectName } from "../util/project"
import { useDialog } from "../ui/dialog"
import { useToast } from "../ui/toast"
import { DialogSessionRename } from "./dialog-session-rename"
import { Keymap } from "../context/keymap"
import { SPINNER_FRAMES } from "./spinner-frames"
import { Spinner } from "./spinner"

export const TAB_SPINNERS = {
  dots: { frames: SPINNER_FRAMES, interval: 80 },
  arcs: { frames: ["◜", "◝", "◞", "◟"], interval: 120 },
  quadrants: { frames: ["◴", "◷", "◶", "◵"], interval: 120 },
  line: { frames: ["|", "/", "-", "\\"], interval: 120 },
}
export type TabSpinner = keyof typeof TAB_SPINNERS

export const TAB_UNREAD_MARKERS = {
  "small-dot": "•",
  dot: "●",
  square: "▪",
  "large-square": "■",
}
export type TabUnreadMarker = keyof typeof TAB_UNREAD_MARKERS

// The add button renders as " + " at the end of the strip, so the tab layout leaves it room.
const ADD_TAB_WIDTH = 3
// One cell of status (a spinner frame, `!`, `?` or the unread mark) and one cell of separation
// before the title, so titles line up across the strip whatever their status is.
const INDICATOR_WIDTH = 2
const CONTEXT_MENU_WIDTH = 20
const MIDDLE_MOUSE_BUTTON = 1
const RIGHT_MOUSE_BUTTON = 2
const MOUSE_CLOSE_HOLD_MS = 5_000
const NEEDS_YOU_HINT = "alt+shift+↑↓"

type MouseCloseHold = {
  items: string[]
  ids: string[]
  widths: number[]
  closed: string
  target: string
  x: number
}

type TabContextMenuState = {
  x: number
  y: number
  sessionID?: string
  title?: string
}

type ContextController = ReturnType<typeof useSessionTabs>
export type SessionTabsStatus = Omit<ReturnType<ContextController["status"]>, "unread"> & {
  unread: SessionTabUnread | undefined
}
export const EMPTY_SESSION_TAB_STATUS: SessionTabsStatus = {
  unread: undefined,
  promptPulse: 0,
  attention: false,
  busy: false,
  renaming: false,
}
export type SessionTabsController = Pick<ContextController, "tabs" | "current" | "select" | "close" | "move"> & {
  newTab?: () => boolean
  add?: () => void
  detail?: (sessionID: string) => string | undefined
  rename?: (sessionID: string) => void
  search?: () => void
  status(sessionID: string): SessionTabsStatus
}
const NEW_SESSION_TAB: SessionTab = { sessionID: "new", title: NEW_SESSION_TAB_TITLE }
function tabFeedbackColor(status: SessionTabsStatus, theme: ReturnType<typeof useTheme>) {
  if (status.attention) return theme.text.attention
  if (status.unread === "error") return theme.text.feedback.error.base
  return undefined
}

function tabIndicatorLabel(status: SessionTabsStatus, spinner: TabSpinner, marker: string) {
  if (status.attention === "permission") return "!"
  if (status.attention === "question") return "?"
  if (status.unread) return marker
  if (status.busy && !status.attention) return TAB_SPINNERS[spinner].frames[0]
  return ""
}

function tabIndicatorColor(status: SessionTabsStatus, theme: ReturnType<typeof useTheme>) {
  if (status.attention) return theme.text.attention
  if (status.busy) return theme.text.activity
  if (status.unread === "error") return theme.text.feedback.error.base
  return theme.text.attention
}

function heldSessionTabLayout(hold: MouseCloseHold, tabs: readonly SessionTab[]) {
  const ids = tabs.map((tab) => tab.sessionID)
  const expected = hold.items.filter((id) => id !== hold.closed)
  const unchanged = ids.length === hold.items.length && ids.every((id, index) => id === hold.items[index])
  const removed = ids.length === expected.length && ids.every((id, index) => id === expected[index])
  if (!unchanged && !removed) return undefined

  const visibleIDs = hold.ids.filter((id) => ids.includes(id))
  if (removed && !visibleIDs.includes(hold.target)) {
    visibleIDs.push(hold.target)
    visibleIDs.sort((a, b) => ids.indexOf(a) - ids.indexOf(b))
  }
  const positions = visibleIDs.map((id) => ids.indexOf(id))
  const start = positions[0]
  if (start === undefined || positions.some((position, index) => position !== start + index)) return undefined
  const visible = visibleIDs.flatMap((id) => tabs.find((tab) => tab.sessionID === id) ?? [])
  if (visible.length !== visibleIDs.length) return undefined

  const widths = visibleIDs.map((id) => hold.widths[hold.ids.indexOf(id)] ?? 1)
  if (removed) {
    const index = visibleIDs.indexOf(hold.target)
    if (index === -1) return undefined
    const leading = start > 0 ? sessionTabOverflowWidth(start) : 0
    const preceding = widths.slice(0, index).reduce((sum, width) => sum + width, 0)
    // The close glyph sits one cell in from the right edge: x = tab start + width - 2.
    const width = hold.x - leading - preceding + 2
    if (width < 1) return undefined
    widths[index] = width
  }
  return {
    tabs: visible,
    widths,
    before: start,
    after: tabs.length - start - visible.length,
    start,
    total: widths.reduce((sum, width) => sum + width, 0),
  }
}

function TabContextMenu(props: { state: TabContextMenuState; tabs: SessionTabsController; onClose: () => void }) {
  const dimensions = useTerminalDimensions()
  const theme = useTheme()
  const background = () => theme.background.base
  const actionHovered = () => theme.background.action.primary.hovered
  const dialog = useDialog()
  const clipboard = useClipboard()
  const toast = useToast()
  onCleanup(Keymap.use().mode.push("menu"))
  Keymap.createLayer(() => ({
    mode: "menu",
    commands: [{ bind: "escape,ctrl+c", title: "Close tab menu", group: "Tabs", run: props.onClose }],
  }))
  const actions = createMemo(() => {
    const sessionID = props.state.sessionID
    const title = props.state.title
    return [
      ...(props.tabs.add ? [{ title: "New tab", run: () => props.tabs.add?.() }] : []),
      ...(sessionID
        ? [
            {
              title: "Rename",
              run: () =>
                props.tabs.rename ? props.tabs.rename(sessionID) : DialogSessionRename.show(dialog, sessionID, title),
            },
            {
              title: "Copy session ID",
              run: () =>
                void clipboard
                  .write(sessionID)
                  .then((result) => toast.show(copyNotice(result)))
                  .catch(toast.error),
            },
            { title: "Close", run: () => props.tabs.close(sessionID) },
          ]
        : []),
    ]
  })
  const [selected, setSelected] = createSignal<number>()
  const top = () => Math.max(0, Math.min(props.state.y + 1, dimensions().height - actions().length))
  const left = () => Math.max(0, Math.min(props.state.x, dimensions().width - CONTEXT_MENU_WIDTH))
  const run = (index: number) => {
    const action = actions()[index]
    props.onClose()
    action?.run()
  }

  return (
    <Portal
      ref={(container) => {
        if (!(container instanceof BoxRenderable)) return
        // Portal's wrapper otherwise follows the full-height app in root layout.
        container.position = "absolute"
        container.left = 0
        container.top = 0
        container.zIndex = 2500
      }}
    >
      <box
        position="absolute"
        left={0}
        top={0}
        width={dimensions().width}
        height={dimensions().height}
        zIndex={2500}
        onMouseDown={(event) => {
          props.onClose()
          event.preventDefault()
          event.stopPropagation()
        }}
      >
        <box
          position="absolute"
          left={left()}
          top={top()}
          height={actions().length}
          width={CONTEXT_MENU_WIDTH}
          flexDirection="column"
          backgroundColor={background()}
          onMouseDown={(event) => {
            if (event.button === RIGHT_MOUSE_BUTTON) props.onClose()
            event.preventDefault()
            event.stopPropagation()
          }}
        >
          <For each={actions()}>
            {(action, index) => (
              <box
                width="100%"
                paddingLeft={1}
                paddingRight={1}
                backgroundColor={selected() === index() ? actionHovered() : undefined}
                onMouseOver={() => setSelected(index())}
                onMouseOut={() => setSelected(undefined)}
                onMouseUp={(event) => {
                  event.preventDefault()
                  event.stopPropagation()
                  if (event.button === RIGHT_MOUSE_BUTTON) return
                  run(index())
                }}
              >
                <text fg={theme.text.action.primary.base} selectable={false}>
                  {action.title}
                </text>
              </box>
            )}
          </For>
        </box>
      </box>
    </Portal>
  )
}

export function SessionTabs(
  props: {
    controller?: SessionTabsController
    animations?: boolean
    spinner?: TabSpinner
    unreadMarker?: TabUnreadMarker
  } = {},
) {
  return (
    <HorizontalSessionTabs
      controller={props.controller}
      animations={props.animations}
      spinner={props.spinner}
      unreadMarker={props.unreadMarker}
    />
  )
}

function HorizontalSessionTabs(props: {
  controller?: SessionTabsController
  animations?: boolean
  spinner?: TabSpinner
  unreadMarker?: TabUnreadMarker
}) {
  const tabs = props.controller ?? useSessionTabs()
  const data = props.controller ? undefined : useData()
  const dimensions = useTerminalDimensions()
  const theme = useTheme()
  const config = useConfig().data
  const animations = () => props.animations ?? config.animations ?? true
  const [addHovered, setAddHovered] = createSignal(false)
  const [hoveredTab, setHoveredTab] = createSignal<string>()
  const hovered = () => hoveredTab()
  // OpenTUI captures the first drag target, which may differ from the tab pressed on a fast move.
  const [dragging, setDragging] = createSignal<string>()
  // A drag reorders a local preview and persists one move on release instead of writing
  // per slot crossing; the preview holds after release until the store reflects the move,
  // so the strip never flashes the pre-drag order while the write is in flight.
  const [preview, setPreview] = createSignal<{ sessionID: string; index: number }>()
  const [contextMenu, setContextMenu] = createSignal<TabContextMenuState>()
  const [closeHold, setCloseHold] = createSignal<MouseCloseHold>()
  let strip: { screenX: number; screenY: number; width: number; height: number } | undefined
  let didDrag = false
  let addPressed = false
  let closeHoldTimer: ReturnType<typeof setTimeout> | undefined
  let releasingCloseHold = false
  const clearCloseHold = () => {
    setCloseHold(undefined)
    if (closeHoldTimer) clearTimeout(closeHoldTimer)
    closeHoldTimer = undefined
  }
  const releaseCloseHold = () => {
    if (!closeHold()) return
    releasingCloseHold = true
    clearCloseHold()
  }
  onCleanup(clearCloseHold)
  // A captured drag ends with a synthetic up on its drop target; do not turn that into a click.
  let suppressClick = false
  const unreadColor = () => theme.text.attention
  const newTab = () => tabs.newTab?.() ?? false
  const activeID = createMemo(() => (newTab() ? NEW_SESSION_TAB.sessionID : tabs.current()))
  const ordered = createMemo(() => {
    const pending = preview()
    if (!pending) return tabs.tabs()
    return moveSessionTab(tabs.tabs(), pending.sessionID, pending.index)
  })
  // The promoted new-session slot joins the strip as the active tab; the idle plus affordance
  // and the promoted slot are mutually exclusive states of one control.
  const items = createMemo(() => (newTab() ? [...ordered(), NEW_SESSION_TAB] : ordered()))
  const showPlus = () => Boolean(tabs.add) && !newTab()
  createEffect(() => {
    const pending = preview()
    if (!pending || dragging()) return
    const index = tabs.tabs().findIndex((tab) => tab.sessionID === pending.sessionID)
    if (index === -1 || index === Math.min(pending.index, tabs.tabs().length - 1)) setPreview(undefined)
  })
  const heldLayout = createMemo(() => {
    const hold = closeHold()
    return hold ? heldSessionTabLayout(hold, items()) : undefined
  })
  const layout = createMemo(
    (previous: ReturnType<typeof adaptiveSessionTabLayout> | undefined) =>
      heldLayout() ??
      adaptiveSessionTabLayout(
        items(),
        activeID(),
        dimensions().width - (showPlus() ? ADD_TAB_WIDTH : 0),
        previous?.start,
      ),
  )
  createEffect(() => {
    if (closeHold() && !heldLayout()) clearCloseHold()
  })
  const statuses = createMemo(
    () =>
      new Map(
        layout().tabs.map((tab) => {
          const status = tab === NEW_SESSION_TAB ? EMPTY_SESSION_TAB_STATUS : tabs.status(tab.sessionID)
          return [
            tab.sessionID,
            {
              ...status,
              complete: sessionTabComplete(status.unread, status.busy),
            },
          ] as const
        }),
      ),
  )
  const targets = createMemo(() => ({
    widths: layout().widths,
    selections: layout().tabs.map((tab) => Number(tab.sessionID === activeID())),
    activities: layout().tabs.map((tab) => Number(statuses().get(tab.sessionID)!.complete)),
  }))
  const motion = createAnimatable(targets(), {
    enabled: animations,
    transition: spring({ visualDuration: 0.1 }),
  })
  const identity = createMemo(() =>
    layout()
      .tabs.map((tab) => tab.sessionID)
      .join(":"),
  )
  let signature = ""
  let total = 0
  let terminalWidth = dimensions().width

  // createComputed runs before render effects, so seeded widths are visible on the first frame
  // of a membership change instead of flashing the final layout.
  createComputed(() => {
    const next = targets()
    const nextSignature = identity()
    const changed = Boolean(signature) && signature !== nextSignature
    const resized = Boolean(total) && total !== layout().total
    const terminalResized = terminalWidth !== dimensions().width
    const previous = signature
    signature = nextSignature
    total = layout().total
    terminalWidth = dimensions().width
    const releasing = releasingCloseHold
    releasingCloseHold = false
    if (terminalResized && closeHold()) {
      clearCloseHold()
      return
    }
    if (closeHold() && heldLayout()) {
      const current = untrack(motion.value)
      const seeded = changed
        ? seedSessionTabMotion(
            previous.split(":"),
            layout().tabs.map((tab) => tab.sessionID),
            current,
            next,
          )
        : current
      if (!seeded) return motion.jump(next)
      motion.jump({ ...seeded, widths: next.widths })
      return motion.animate(next)
    }
    if (!changed && !resized) return motion.animate(next)
    // Identity-stable total changes are terminal resizes and still jump.
    if (!changed) return releasing ? motion.animate(next) : motion.jump(next)
    const seeded = seedSessionTabMotion(
      previous.split(":"),
      layout().tabs.map((tab) => tab.sessionID),
      untrack(motion.value),
      next,
    )
    if (!seeded) return motion.jump(next)
    motion.jump(seeded)
    motion.animate(next)
  })

  const activeIndex = createMemo(() => layout().tabs.findIndex((tab) => tab.sessionID === activeID()))
  const visuals = createMemo(() => {
    const current = signature === identity() && total === layout().total ? motion.value() : targets()
    const widths = current.widths.map((width) => Math.max(1, Math.round(width)))
    const active = activeIndex()
    const remainder = layout().total - widths.reduce((sum, width) => sum + width, 0)
    // Absorb only rounding slack; membership animations leave a real gap while widths grow into place.
    if (active !== -1 && Math.abs(remainder) <= layout().tabs.length) widths[active] += remainder
    return new Map(
      layout().tabs.map((tab, index) => [
        tab.sessionID,
        {
          width: widths[index],
          selection: current.selections[index] ?? Number(tab.sessionID === activeID()),
          activity: current.activities[index] ?? Number(statuses().get(tab.sessionID)!.complete),
        },
      ]),
    )
  })

  const holdCloseCell = (sessionID: string, x: number) => {
    if (!strip) return clearCloseHold()
    const current = layout()
    const index = current.tabs.findIndex((tab) => tab.sessionID === sessionID)
    const all = items()
    const itemIndex = all.findIndex((tab) => tab.sessionID === sessionID)
    const target = all[itemIndex + 1] ?? all[itemIndex - 1]
    if (index === -1 || itemIndex === -1 || !target) return clearCloseHold()
    const ids = current.tabs.map((tab) => tab.sessionID)
    const values = ids.map((id) => visuals().get(id))
    if (values.some((value) => !value)) return clearCloseHold()
    setCloseHold({
      items: all.map((tab) => tab.sessionID),
      ids,
      widths: values.map((value) => value!.width),
      closed: sessionID,
      target: target.sessionID,
      x: x - strip.screenX,
    })
    if (closeHoldTimer) clearTimeout(closeHoldTimer)
    closeHoldTimer = setTimeout(releaseCloseHold, MOUSE_CLOSE_HOLD_MS)
  }

  // Map an absolute pointer column to the items index of the visible slot beneath it.
  const slotAt = (x: number) => {
    if (!strip) return undefined
    const stripX = x - strip.screenX
    let edge = layout().before > 0 ? sessionTabOverflowWidth(layout().before) : 0
    for (const [index, width] of layout().widths.entries()) {
      edge += width
      if (stripX < edge) return layout().before + index
    }
    return layout().before + layout().widths.length - 1
  }

  const release = () => {
    const source = dragging()
    if (!source) return
    if (didDrag) suppressClick = true
    setDragging(undefined)
    const pending = preview()
    if (pending?.sessionID === source) tabs.move(pending.sessionID, pending.index)
    if (source === NEW_SESSION_TAB.sessionID) return
    tabs.select(source)
  }

  const drag = (event: MouseEvent) => {
    const source = dragging()
    if (!source || source === NEW_SESSION_TAB.sessionID) return
    didDrag = true
    const slot = slotAt(event.x)
    const target = slot === undefined ? undefined : Math.min(slot, tabs.tabs().length - 1)
    const sourceIndex = items().findIndex((item) => item.sessionID === source)
    if (target !== undefined && target !== sourceIndex && preview()?.index !== target) {
      setPreview({ sessionID: source, index: target })
    }
  }

  return (
    <box
      ref={(element) => (strip = element)}
      height={2}
      flexShrink={0}
      position="relative"
      flexDirection="row"
      zIndex={1}
      onMouseOut={(event) => {
        setHoveredTab(undefined)
        if (!strip) return
        if (
          event.x < strip.screenX ||
          event.x >= strip.screenX + strip.width ||
          event.y < strip.screenY ||
          event.y >= strip.screenY + strip.height
        )
          releaseCloseHold()
      }}
      onMouseUp={(event) => {
        if (event.button === RIGHT_MOUSE_BUTTON) return
        release()
        if (!didDrag) return
        didDrag = false
        queueMicrotask(() => (suppressClick = false))
      }}
      onMouseDrag={drag}
      onMouseDragEnd={release}
    >
      <Show when={layout().before > 0}>
        <text width={sessionTabOverflowWidth(layout().before)} fg={theme.text.muted} selectable={false}>
          ‹{layout().before}
        </text>
      </Show>
      <For each={layout().tabs}>
        {(tab) => {
          const selected = () => activeID() === tab.sessionID
          const status = () => statuses().get(tab.sessionID)!
          const width = () => visuals().get(tab.sessionID)?.width ?? 1
          const dragged = () => dragging() === tab.sessionID
          const title = () => data?.session.get(tab.sessionID)?.title ?? tab.title ?? "Untitled session"
          // The close mark takes the title's last cell while hovered, so the title yields two cells.
          const restingTitleWidth = () => Math.max(1, width() - 1 - INDICATOR_WIDTH)
          const hoveredTitleWidth = () => Math.max(1, restingTitleWidth() - 2)
          const availableTitleWidth = () => (hovered() === tab.sessionID ? hoveredTitleWidth() : restingTitleWidth())
          const visibleTitle = createMemo(() => Locale.takeWidth(title(), availableTitleWidth()))
          const runs = () => status().busy && !status().attention
          const foreground = () => (selected() || hovered() === tab.sessionID ? theme.text.base : theme.text.muted)
          const spinner = () => TAB_SPINNERS[props.spinner ?? "dots"]
          const [closeHovered, setCloseHovered] = createSignal(false)
          const closeColor = () => tint(theme.text.muted, theme.text.base, 0.6)
          return (
            <box
              width={width()}
              height={2}
              flexShrink={0}
              flexDirection="column"
              onMouseOver={() => setHoveredTab(tab.sessionID)}
              onMouseOut={() => setHoveredTab(undefined)}
              onMouseDown={(event) => {
                if (event.button === MIDDLE_MOUSE_BUTTON) {
                  releaseCloseHold()
                  didDrag = false
                  setDragging(undefined)
                  tabs.close(tab === NEW_SESSION_TAB ? undefined : tab.sessionID)
                  event.preventDefault()
                  event.stopPropagation()
                  return
                }
                if (event.button === RIGHT_MOUSE_BUTTON) {
                  releaseCloseHold()
                  didDrag = false
                  setDragging(undefined)
                  setContextMenu({
                    x: event.x,
                    y: event.y,
                    sessionID: tab === NEW_SESSION_TAB ? undefined : tab.sessionID,
                    title: tab === NEW_SESSION_TAB ? undefined : tab.title,
                  })
                  event.preventDefault()
                  event.stopPropagation()
                  return
                }
                didDrag = false
                releaseCloseHold()
                setDragging(tab.sessionID)
              }}
            >
              <box width="100%" height={1} flexDirection="row">
                <box
                  width={INDICATOR_WIDTH}
                  height={1}
                  flexShrink={0}
                  justifyContent="flex-end"
                  paddingRight={1}
                >
                  <Show
                    when={runs() && animations()}
                    fallback={
                      <text fg={tabIndicatorColor(status(), theme)} selectable={false}>
                        {tabIndicatorLabel(status(), props.spinner ?? "dots", TAB_UNREAD_MARKERS[props.unreadMarker ?? "small-dot"])}
                      </text>
                    }
                  >
                    <Spinner
                      frames={spinner().frames}
                      interval={spinner().interval}
                      color={tabIndicatorColor(status(), theme)}
                    />
                  </Show>
                </box>
                <text
                  width={availableTitleWidth()}
                  height={1}
                  fg={foreground()}
                  attributes={status().renaming ? TextAttributes.DIM : undefined}
                  wrapMode="none"
                  selectable={false}
                >
                  {visibleTitle()}
                </text>
                <text
                  position="absolute"
                  right={1}
                  zIndex={2}
                  width={1}
                  fg={closeHovered() ? theme.text.base : closeColor()}
                  selectable={false}
                  onMouseOver={() => setCloseHovered(true)}
                  onMouseOut={() => setCloseHovered(false)}
                  onMouseDown={(event) => {
                    if (event.button === RIGHT_MOUSE_BUTTON || hovered() !== tab.sessionID) return
                    didDrag = false
                    event.stopPropagation()
                  }}
                  onMouseUp={(event) => {
                    if (event.button === RIGHT_MOUSE_BUTTON) return
                    if (suppressClick) return
                    // The close mark only renders while hovered; without motion events a click can
                    // land here first, and must select the tab instead of closing it invisibly.
                    if (hovered() !== tab.sessionID) return
                    event.stopPropagation()
                    holdCloseCell(tab.sessionID, event.x)
                    tabs.close(tab === NEW_SESSION_TAB ? undefined : tab.sessionID)
                  }}
                >
                  {hovered() === tab.sessionID ? "✕" : ""}
                </text>
              </box>
              <text height={1} fg={theme.text.base} wrapMode="none" selectable={false}>
                {selected() ? `  ${"─".repeat(Math.max(1, stringWidth(visibleTitle())))}` : ""}
              </text>
            </box>
          )
        }}
      </For>
      <Show when={layout().after > 0}>
        <text width={sessionTabOverflowWidth(layout().after)} fg={theme.text.muted} selectable={false}>
          {" " + layout().after}›
        </text>
      </Show>
      <Show when={showPlus()}>
        <text
          width={ADD_TAB_WIDTH}
          fg={addHovered() ? theme.text.base : theme.text.muted}
          bg={addHovered() ? theme.background.action.primary.hovered : undefined}
          selectable={false}
          onMouseOver={() => setAddHovered(true)}
          onMouseOut={() => setAddHovered(false)}
          onMouseDown={(event) => {
            releaseCloseHold()
            didDrag = false
            setDragging(undefined)
            addPressed = event.button !== RIGHT_MOUSE_BUTTON
            if (addPressed) return
            setContextMenu({ x: event.x, y: event.y })
            event.preventDefault()
            event.stopPropagation()
          }}
          onMouseUp={(event) => {
            if (event.button === RIGHT_MOUSE_BUTTON) return
            if (suppressClick) return
            if (!addPressed) return
            addPressed = false
            tabs.add?.()
          }}
          onMouseDragEnd={() => (addPressed = false)}
        >
          {" + "}
        </text>
      </Show>
      <Show when={contextMenu()}>
        {(state) => <TabContextMenu state={state()} tabs={tabs} onClose={() => setContextMenu(undefined)} />}
      </Show>
    </box>
  )
}
