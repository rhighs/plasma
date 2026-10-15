import { createEffect, createSignal, onCleanup, Show } from "solid-js"
import { useTheme } from "../context/theme"
import { useConfig } from "../config"
import type { JSX } from "@opentui/solid"
import type { RGBA } from "@opentui/core"
import { SPINNER_FRAMES } from "./spinner-frames"
import { ShimmerText } from "./shimmer-text"

export { SPINNER_FRAMES } from "./spinner-frames"

/** Calm enough to read: the arc set has four frames, so 120 ms is one full turn per half second. */
const INTERVAL = 120

/** The activity mark: a shimmer sweeps it instead of a frame rotating under it. */
export const ACTIVITY_MARK = "✳"

/**
 * The house spinner. It owns its own frame clock so no renderer-wide component has to be
 * registered: the frames advance on a signal, and with animations off the glyph holds still.
 */
export function Spinner(props: {
  children?: JSX.Element
  color?: RGBA
  shimmer?: RGBA
  frames?: readonly string[]
  interval?: number
}) {
  const theme = useTheme()
  const config = useConfig().data
  const color = () => props.color ?? theme.text.muted
  const mark = () => props.frames === undefined
  const frames = () => props.frames ?? SPINNER_FRAMES
  const [frame, setFrame] = createSignal(0)
  createEffect(() => {
    if (mark() || !(config.animations ?? true)) {
      setFrame(0)
      return
    }
    const timer = setInterval(() => setFrame((value) => (value + 1) % frames().length), props.interval ?? INTERVAL)
    onCleanup(() => clearInterval(timer))
  })
  const glyph = () => (mark() ? ACTIVITY_MARK : (frames()[frame() % frames().length] ?? "⋯"))
  // A bare spinner beside a long sibling shrinks to a fractional width that rounds to 0, so the
  // glyph paints on top of the row gap. Only a labeled spinner may shrink (to wrap its text).
  return (
    <Show
      when={config.animations ?? true}
      fallback={<text fg={color()}>{props.children ? <>⋯ {props.children}</> : "⋯"}</text>}
    >
      <Show
        when={props.shimmer ?? (mark() ? theme.text.base : undefined)}
        fallback={
          <box flexDirection="row" gap={1} flexShrink={props.children ? 1 : 0}>
            <box flexShrink={0}>
              <text fg={color()}>{glyph()}</text>
            </box>
            <Show when={props.children}>
              <text fg={color()}>{props.children}</text>
            </Show>
          </box>
        }
      >
        {(shimmer) => (
          <ShimmerText fg={color()} shimmer={shimmer()}>
            {glyph()} {props.children}
          </ShimmerText>
        )}
      </Show>
    </Show>
  )
}
