import {
  BoxRenderable,
  RGBA,
  TextAttributes,
  type MouseEvent,
} from "@opentui/core"
import {
  For,
  Index,
  Show,
  createComputed,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  untrack,
} from "solid-js"
import { Portal, useTerminalDimensions } from "@opentui/solid"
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
  sessionTabNumberLabel,
  seedSessionTabMotion,
  sessionTabOverflowWidth,
  type SessionTab,
  type SessionTabUnread,
} from "../context/session-tabs-model"
import { createAnimatable, spring, tween } from "../ui/animation"
import { Locale } from "../util/locale"
import { stringWidth } from "../util/string-width"
import { TabPulse, unreadGlowIntensity } from "./tab-pulse"
import { tint } from "../theme/color"
import { marqueeCycleWidth, marqueeOverflows, marqueeTextParts } from "../util/marquee"
import { useDialog } from "../ui/dialog"
import { useToast } from "../ui/toast"
import { DialogSessionRename } from "./dialog-session-rename"
import { Keymap } from "../context/keymap"
import { BRAILLE_FRAMES, SPINNER_FRAMES } from "./spinner-frames"
import { ACTIVITY_MARK, Spinner } from "./spinner"
import "./title-shimmer"

export const TAB_SPINNERS = {
  /** The house mark: a shimmer sweep, no rotating frames. */
  mark: { frames: undefined, interval: 0 },
  dots: { frames: BRAILLE_FRAMES, interval: 80 },
  arcs: { frames: SPINNER_FRAMES, interval: 120 },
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

// A long title fades out over its last cells instead of cutting hard.
const FADE_WIDTH = 4
// The add button renders as " + " at the end of the strip, so the tab layout leaves it room.
const ADD_TAB_WIDTH = 3
const MARQUEE_DELAY = 600
const MARQUEE_INTERVAL = 80
const CONTEXT_MENU_WIDTH = 20
const MIDDLE_MOUSE_BUTTON = 1
const RIGHT_MOUSE_BUTTON = 2
const MOUSE_CLOSE_HOLD_MS = 5_000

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
  rename?: (sessionID: string) => void
  status(sessionID: string): SessionTabsStatus
}
const NEW_SESSION_TAB: SessionTab = { sessionID: "new", title: NEW_SESSION_TAB_TITLE }
const glowTextColor = (base: RGBA, glow: RGBA, index: number, width: number, level = 1) =>
  tint(base, glow, 0.12 * unreadGlowIntensity(index, width) * level)

function tabFeedbackColor(status: SessionTabsStatus, theme: ReturnType<typeof useTheme>) {
  if (status.attention) return theme.text.attention
  if (status.unread === "error") return theme.text.feedback.error.base
  return undefined
}

function TabIndicator(props: {
  status: SessionTabsStatus
  label: string
  idleLabel?: string
  width: number
  centered?: boolean
  color: RGBA
  activityColor: RGBA
  unreadColor: RGBA
  backgroundColor: RGBA
  flashColor: RGBA
  animations: boolean
  numbers: boolean
  selected?: boolean
  spinner?: TabSpinner
  unreadMarker?: TabUnreadMarker
  attributes?: number
}) {
  const runs = () => props.status.busy && !props.status.attention
  const pending = createMemo(() => props.status.busy || Boolean(props.status.attention))
  const unread = createMemo(() => Boolean(props.status.unread) && !pending())
  const unreadColor = createMemo<RGBA>((previous) => (unread() ? props.unreadColor : previous), props.unreadColor)
  const fade = createAnimatable(
    { opacity: unread() ? 1 : 0 },
    { enabled: () => props.animations, transition: tween({ duration: 0.18 }) },
  )
  createComputed(() => {
    if (unread()) return fade.jump({ opacity: 1 })
    if (pending()) return fade.jump({ opacity: 0 })
    fade.animate({ opacity: 0 })
  })
  const fading = () => !props.status.unread && fade.value().opacity > 0
  const color = () => {
    if (runs() && !props.numbers) return props.activityColor
    if (props.numbers || props.selected) return props.color
    if (unread()) return props.unreadColor
    if (!fading()) return props.color
    const opacity = fade.value().opacity
    // Brighten during the first fifth, then dissolve into the tab background.
    const flash = Math.max(0, 1 - Math.abs(opacity - 0.8) / 0.2)
    return tint(props.backgroundColor, tint(unreadColor(), props.flashColor, flash * 0.3), Math.min(1, opacity / 0.8))
  }
  const spinner = () => TAB_SPINNERS[props.spinner ?? "mark"]
  const label = () => {
    if (props.numbers) return props.label
    if (props.status.attention === "permission") return "!"
    if (props.status.attention === "question") return "?"
    if (runs()) return spinner().frames?.[0] ?? ACTIVITY_MARK
    if (props.label === "+") return "+"
    if (props.status.unread || fading()) return TAB_UNREAD_MARKERS[props.unreadMarker ?? "small-dot"]
    return props.idleLabel ?? ""
  }
  return (
    <box
      width={props.width + (props.centered ? 0 : 1)}
      height={props.centered ? 1 : undefined}
      flexShrink={0}
      flexDirection="row"
      justifyContent={props.centered ? "center" : "flex-end"}
      paddingRight={props.centered ? 0 : 1}
    >
      <Show
        when={runs() && props.animations && !props.numbers}
        fallback={
          <text fg={color()} selectable={false} attributes={props.attributes}>
            {label()}
          </text>
        }
      >
        <Spinner frames={spinner().frames} interval={spinner().interval} color={color()} />
      </Show>
    </box>
  )
}

function createGlowLevel(dimmed: () => boolean, animations: () => boolean) {
  const motion = createAnimatable(
    { level: dimmed() ? 0.7 : 1 },
    { enabled: animations, transition: tween({ duration: 0.2 }) },
  )
  createEffect(() => motion.animate({ level: dimmed() ? 0.7 : 1 }))
  return () => motion.value().level
}

function createNumberIgnition(runs: () => boolean, prompt: () => number, animations: () => boolean) {
  const ignition = createAnimatable({ level: 0 }, { enabled: animations, transition: tween({ duration: 0.7 }) })
  let wasRunning = runs()
  let promptPulse = prompt()
  createEffect(() => {
    const running = runs()
    const nextPromptPulse = prompt()
    if (running !== wasRunning || nextPromptPulse !== promptPulse) {
      ignition.jump({ level: 0.85 })
      ignition.animate({ level: 0 })
    }
    wasRunning = running
    promptPulse = nextPromptPulse
  })
  return ignition
}

function fadeTitleColor(color: RGBA, background: RGBA, index: number, length: number, leading: number) {
  const fade = (position: number) => (position <= 0 ? 0 : 0.2 + 0.72 * ((position - 1) / Math.max(1, FADE_WIDTH - 1)))
  const start = index < FADE_WIDTH ? FADE_WIDTH - index : 0
  const end = index - (length - FADE_WIDTH) + 1
  const opacity = Math.max(fade(start) * leading, fade(end))
  return opacity === 0 ? color : tint(color, background, opacity)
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

export function createMarquee(animations: () => boolean) {
  const [offset, setOffset] = createSignal(0)
  const [active, setActive] = createSignal<string>()
  const leading = createAnimatable({ opacity: 0 }, { enabled: animations, transition: tween({ duration: 0.25 }) })
  let delay: ReturnType<typeof setTimeout> | undefined
  let interval: ReturnType<typeof setInterval> | undefined
  let cycleWidth = 0

  const clear = () => {
    if (delay) clearTimeout(delay)
    if (interval) clearInterval(interval)
    delay = undefined
    interval = undefined
  }
  const scroll = () => {
    interval = setInterval(
      () =>
        setOffset((value) => {
          if (value + 1 < cycleWidth) return value + 1
          clear()
          leading.animate({ opacity: 0 })
          return 0
        }),
      MARQUEE_INTERVAL,
    )
  }
  const enter = (sessionID: string, title: string, width: number) => {
    if (!marqueeOverflows(title, width)) {
      reset()
      return
    }
    if (active() === sessionID) return
    clear()
    cycleWidth = marqueeCycleWidth(title)
    setActive(sessionID)
    setOffset(0)
    leading.jump({ opacity: 0 })
    delay = setTimeout(() => {
      setOffset(1)
      leading.animate({ opacity: 1 })
      scroll()
    }, MARQUEE_DELAY)
  }
  const leave = (sessionID: string) => {
    if (active() !== sessionID) return
    reset()
  }
  const reset = () => {
    clear()
    setActive(undefined)
    setOffset(0)
    leading.jump({ opacity: 0 })
  }
  onCleanup(clear)

  return { offset, active, enter, leave, reset, leading: () => leading.value().opacity }
}

export function createTabMarquee(animations: () => boolean) {
  const [hovered, setHovered] = createSignal<string>()
  const marquee = createMarquee(animations)
  let hoverClear: ReturnType<typeof setTimeout> | undefined

  const enter = (sessionID: string, title: string, width: number) => {
    if (hoverClear) clearTimeout(hoverClear)
    setHovered(sessionID)
    marquee.enter(sessionID, title, width)
  }
  const leave = (sessionID: string) => {
    if (hoverClear) clearTimeout(hoverClear)
    hoverClear = setTimeout(() => {
      if (hovered() !== sessionID) return
      setHovered(undefined)
      marquee.leave(sessionID)
    })
  }
  const leaveHovered = () => {
    const sessionID = hovered()
    if (sessionID) leave(sessionID)
  }
  const reset = () => {
    if (hoverClear) clearTimeout(hoverClear)
    hoverClear = undefined
    setHovered(undefined)
    marquee.reset()
  }
  onCleanup(() => {
    if (hoverClear) clearTimeout(hoverClear)
  })

  return { ...marquee, hovered, enter, leave, leaveHovered, reset }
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

export function SessionTabs(props: {
  controller?: SessionTabsController
  animations?: boolean
  spinner?: TabSpinner
  unreadMarker?: TabUnreadMarker
  indicators?: "status" | "numbers"
}) {
  const tabs = props.controller ?? useSessionTabs()
  const data = props.controller ? undefined : useData()
  const numbers = () => (props.indicators ?? config.tabs.indicators) === "numbers"
  const dimensions = useTerminalDimensions()
  const theme = useTheme()
  const config = useConfig().data
  const animations = () => props.animations ?? config.animations ?? true
  const [addHovered, setAddHovered] = createSignal(false)
  const marquee = createTabMarquee(animations)
  const hovered = marquee.hovered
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
  const activeNumber = () => theme.text.formfield.selected
  const idleNumber = () => tint(theme.text.formfield.base, theme.background.base, 0.55)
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
  createEffect(() => {
    const active = marquee.active()
    if (active && !layout().tabs.some((tab) => tab.sessionID === active)) marquee.reset()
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
      height={1}
      flexShrink={0}
      position="relative"
      flexDirection="row"
      zIndex={1}
      onMouseOut={(event) => {
        marquee.leaveHovered()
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
          const selection = () => visuals().get(tab.sessionID)?.selection ?? Number(selected())
          const activity = () => visuals().get(tab.sessionID)?.activity ?? Number(status().complete)
          const dragged = () => dragging() === tab.sessionID
          const background = createMemo(() => {
            const lifted = (hovered() === tab.sessionID || dragged()) && !selected()
            const base = lifted ? theme.background.action.primary.hovered : theme.background.base
            return tint(base, theme.background.action.primary.selected, dragged() ? 1 : selection())
          })
          const pulseColor = () => tint(background(), theme.text.base, 0.45)
          // The edge flash washes toward a brighter stop on the same background-to-text ramp,
          // so it reads as a lift of the pulse color rather than a different hue.
          const flashColor = () => tint(background(), theme.text.base, 0.65)
          const feedbackColor = () => tabFeedbackColor(status(), theme)
          const glowLevel = createGlowLevel(() => selected() && Boolean(status().attention), animations)
          const glowColor = createMemo(() => tint(background(), feedbackColor() ?? unreadColor(), glowLevel()))
          const glows = () =>
            Boolean(status().attention || (!selected() && !status().busy && status().unread !== undefined))
          const title = () => data?.session.get(tab.sessionID)?.title ?? tab.title ?? "Untitled session"
          const tabNumber = createMemo(() => items().findIndex((item) => item.sessionID === tab.sessionID) + 1)
          const numberWidth = () => Math.max(2, String(items().length).length)
          // Hovering reveals the close mark, so the title's right bound shifts left of it.
          const restingTitleWidth = () => Math.max(1, width() - 1 - numberWidth())
          const hoveredTitleWidth = () => Math.max(1, restingTitleWidth() - 2)
          const availableTitleWidth = () => (hovered() === tab.sessionID ? hoveredTitleWidth() : restingTitleWidth())
          const scrolling = () => marquee.active() === tab.sessionID
          const visibleTitleParts = createMemo(() =>
            scrolling()
              ? marqueeTextParts(title(), availableTitleWidth(), marquee.offset())
              : Locale.graphemes(Locale.takeWidth(title(), availableTitleWidth())).map((value) => ({
                  value,
                  separator: false,
                })),
          )
          const visibleTitle = createMemo(() =>
            visibleTitleParts()
              .map((part) => part.value)
              .join(""),
          )
          const titleFades = createMemo(
            () => marqueeOverflows(title(), availableTitleWidth()) && availableTitleWidth() > FADE_WIDTH,
          )
          const runs = () => status().busy && !status().attention
          const numberIgnition = createNumberIgnition(runs, () => status().promptPulse, animations)
          const foreground = () => {
            if (hovered() === tab.sessionID) return theme.text.base
            return tint(theme.text.muted, theme.text.base, selection())
          }
          // Title characters sitting over the glow tinge toward its color, following the same
          // spatial falloff as the glow itself; characters beyond the tail stay neutral.
          const characterColor = (index: number, separator: boolean) => {
            const base = foreground()
            const color = glows() ? glowTextColor(base, glowColor(), 1 + numberWidth() + index, width()) : base
            const faded = titleFades()
              ? fadeTitleColor(
                  color,
                  background(),
                  index,
                  visibleTitleParts().length,
                  scrolling() ? marquee.leading() : 0,
                )
              : color
            return separator ? tint(faded, background(), 0.55) : faded
          }
          // The running sweep's level under the number cell, reported by the pulse renderable.
          const [sweepLevel, setSweepLevel] = createSignal(0)
          const [closeHovered, setCloseHovered] = createSignal(false)
          const numberColor = () => {
            const feedback = feedbackColor()
            const base =
              hovered() === tab.sessionID && !selected()
                ? foreground()
                : tint(idleNumber(), tint(theme.text.base, background(), 0.25), selection())
            const color = runs() ? activeNumber() : (feedback ?? tint(base, unreadColor(), activity()))
            // The number brightens faintly as the running sweep passes beneath it.
            return tint(color, theme.text.base, Math.max(numberIgnition.value().level, 0.15 * sweepLevel()))
          }
          const closeColor = () => tint(theme.text.muted, theme.text.base, 0.6)
          return (
            <box
              width={width()}
              position="relative"
              flexDirection="row"
              backgroundColor={background()}
              onMouseOver={() => marquee.enter(tab.sessionID, title(), hoveredTitleWidth())}
              onMouseOut={() => marquee.leave(tab.sessionID)}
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
                marquee.enter(tab.sessionID, title(), hoveredTitleWidth())
                setDragging(tab.sessionID)
              }}
            >
              <TabPulse
                enabled={animations()}
                active={status().busy && !status().attention}
                promptPulse={status().promptPulse}
                complete={status().complete && !status().attention}
                glow={glows()}
                color={pulseColor()}
                glowColor={glowColor()}
                flashColor={flashColor()}
                completionColor={unreadColor()}
                backgroundColor={background()}
                onLevel={setSweepLevel}
              />
              <box zIndex={1} width="100%" flexDirection="row">
                <TabIndicator
                  status={status()}
                  label={tab === NEW_SESSION_TAB ? "+" : sessionTabNumberLabel(tabNumber() - 1)}
                  width={numberWidth()}
                  color={numberColor()}
                  activityColor={theme.text.activity}
                  unreadColor={feedbackColor() ?? unreadColor()}
                  backgroundColor={background()}
                  flashColor={theme.text.base}
                  animations={animations()}
                  numbers={numbers()}
                  spinner={props.spinner}
                  unreadMarker={props.unreadMarker}
                />
                <title_shimmer
                  width={availableTitleWidth()}
                  height={1}
                  fg={foreground()}
                  rename={{ pending: status().renaming, title: title() }}
                  enabled={animations()}
                  backdrop={background()}
                  wrapMode="none"
                  selectable={false}
                  attributes={status().renaming && !animations() ? TextAttributes.DIM : undefined}
                >
                  <Show when={scrolling() || glows() || titleFades()} fallback={visibleTitle()}>
                    <Index each={visibleTitleParts()}>
                      {(part, index) => (
                        <span style={{ fg: characterColor(index, part().separator) }}>{part().value}</span>
                      )}
                    </Index>
                  </Show>
                </title_shimmer>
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
