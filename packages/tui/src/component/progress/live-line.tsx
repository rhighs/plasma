import type { RGBA } from "@opentui/core"
import type { ResolvedTheme } from "@supercode/theme/tui"
import { createEffect, createMemo, on, Show } from "solid-js"
import { tint } from "../../theme/color"
import { createAnimatable, tween } from "../../ui/animation"
import { clock, count, SEP } from "./format"
import { accent } from "./pipeline-view"

export function liveMeta(elapsed?: number, tokens?: number): string {
  return [elapsed === undefined ? "" : clock(elapsed), tokens ? `↓${count(tokens)}` : ""].filter(Boolean).join(SEP)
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
  elapsed?: number
  tokens?: number
  interrupting?: boolean
  animations?: boolean
}) {
  const t = () => props.theme
  return (
    <box id="session-live-line" height={1} flexShrink={0} flexDirection="row" paddingLeft={1}>
      <text wrapMode="none" truncate flexShrink={1} minWidth={0} fg={t().text.muted}>
        <span style={{ fg: accent(t()) }}>{props.pulse} </span>
        <span style={{ fg: t().text.base }}>{props.activity}</span>
        <Show when={liveMeta(props.elapsed, props.tokens)}>
          {(meta) => (
            <span style={{ fg: t().text.muted }}>
              {SEP}
              {meta()}
            </span>
          )}
        </Show>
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
    </box>
  )
}
