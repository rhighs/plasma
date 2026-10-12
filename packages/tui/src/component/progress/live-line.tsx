import type { BoxRenderable, RGBA } from "@opentui/core"
import type { ResolvedTheme } from "@supercode/theme/tui"
import { createEffect, createMemo, createSignal, on, Show } from "solid-js"
import { tint } from "../../theme/color"
import { createAnimatable, tween } from "../../ui/animation"
import { clock, count, SEP } from "./format"
import { accent } from "./pipeline-view"
import { stringWidth } from "../../util/string-width"

/**
 * Cost is omitted when it is unknown or unspent: a provider that declares no prices resolves to
 * zero for every step, and printing `$0.00` there claims a price nobody reported. Elapsed time is
 * omitted when the clock is not running.
 */
export function liveMeta(cost?: number, elapsed?: number): string {
  return [cost ? `$${cost.toFixed(2)}` : "", elapsed === undefined ? "" : clock(elapsed)]
    .filter(Boolean)
    .join(SEP)
}

export function InterruptStatus(props: {
  armed: boolean
  animations?: boolean
  text: RGBA
  subdued: RGBA
  warning: RGBA
  flash?: RGBA
}) {
  const ignition = createAnimatable(
    { level: 0 },
    { enabled: () => props.animations ?? false, transition: tween({ duration: 0.22 }) },
  )
  createEffect(
    on(
      () => props.armed,
      (armed) => {
        if (!armed || !props.animations) return ignition.jump({ level: 0 })
        ignition.jump({ level: 0.75 })
        ignition.animate({ level: 0 })
      },
      { defer: true },
    ),
  )
  const armedColor = createMemo(() => {
    const level = ignition.value().level
    if (level === 0 || !props.flash) return props.warning
    return tint(props.warning, props.flash, level)
  })

  return (
    <text fg={props.armed ? armedColor() : props.text} wrapMode="none" flexShrink={0}>
      ctrl+c{" "}
      <span style={{ fg: props.armed ? armedColor() : props.subdued }}>
        {props.armed ? "interrupting" : "interrupt"}
      </span>
    </text>
  )
}

export function LiveLine(props: {
  theme: ResolvedTheme
  pulse: string
  activity: string
  cost?: number
  elapsed?: number
  tokens?: number
  interrupting?: boolean
  animations?: boolean
}) {
  const t = () => props.theme
  const [width, setWidth] = createSignal(0)
  const meta = () => liveMeta(props.cost, props.elapsed)
  const showMeta = () => {
    const value = meta()
    if (!value) return false
    const interrupt = props.interrupting ? "interrupting" : "interrupt"
    return width() >= stringWidth(`${props.pulse} Working${SEP}${value}${SEP}ctrl+c ${interrupt}`) + 1
  }
  return (
    <box
      id="session-live-line"
      height={1}
      flexShrink={0}
      flexDirection="row"
      onSizeChange={function (this: BoxRenderable) {
        setWidth(this.width)
      }}
    >
      <Show when={width() > 0}>
        <text wrapMode="none" flexShrink={0} fg={t().text.base}>
          <span style={{ fg: accent(t()) }}>{props.pulse} </span>
          Working
        </text>
        <Show when={props.activity.toLowerCase() !== "working" || props.tokens}>
          <text wrapMode="none" truncate flexShrink={1} minWidth={0} fg={t().text.muted}>
            {SEP}
            <Show when={props.activity.toLowerCase() !== "working"}>
              <span style={{ fg: t().text.base }}>{props.activity}</span>
            </Show>
            <Show when={props.tokens}>
              {(tokens) => (
                <>
                  <Show when={props.activity.toLowerCase() !== "working"}>{SEP}</Show>↓{count(tokens())}
                </>
              )}
            </Show>
          </text>
        </Show>
        <text
          width={showMeta() ? stringWidth(`${SEP}${meta()}`) : 0}
          wrapMode="none"
          overflow="hidden"
          flexShrink={0}
          fg={t().text.muted}
        >
          {showMeta() ? `${SEP}${meta()}` : ""}
        </text>
        <text wrapMode="none" flexShrink={0} fg={t().text.muted}>
          {SEP}
        </text>
        <InterruptStatus
          armed={props.interrupting ?? false}
          animations={props.animations}
          text={t().text.muted}
          subdued={t().text.muted}
          warning={t().text.feedback.warning.base}
          flash={t().decrease(t().text.feedback.warning.base, 2)}
        />
      </Show>
    </box>
  )
}
