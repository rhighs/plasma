import type { RGBA } from "@opentui/core"
import type { WorkflowRun } from "@supercode/client"
import type { ResolvedTheme } from "@supercode/theme/tui"
import { For, Show } from "solid-js"
import { GLYPH, SEP, type Mark } from "./format"
import { status, title, type Stage } from "./pipeline"

export const accent = (theme: ResolvedTheme): RGBA => theme.text.activity

export function tone(theme: ResolvedTheme, mark: Mark): RGBA {
  if (mark === "active") return accent(theme)
  if (mark === "failed") return theme.text.feedback.error.base
  if (mark === "done") return theme.text.base
  return theme.text.muted
}

const glyph = (stage: Stage, pulse: string) =>
  stage.paused ? GLYPH.pending : stage.mark === "active" ? pulse : GLYPH[stage.mark]

const rest = (stage: Stage, now: number) => status(stage, now).split(" ").slice(1).join(" ")

export function PipelineLine(props: {
  theme: ResolvedTheme
  run: WorkflowRun
  stages: readonly Stage[]
  now: number
  pulse: string
  hint?: string
  onOpen?: () => void
}) {
  const t = () => props.theme
  const cut = () => {
    const idx = props.stages.findIndex((s) => s.mark === "pending" && !s.paused)
    return idx < 0 ? props.stages.length : idx + 1
  }
  const shown = () => props.stages.slice(0, cut())
  const more = () => props.stages.length - cut()
  return (
    <box height={1} flexShrink={0} flexDirection="row" onMouseUp={() => props.onOpen?.()}>
      <text wrapMode="none" truncate flexGrow={1} flexShrink={1} minWidth={0} fg={t().text.muted}>
        <span style={{ fg: t().text.muted }}>{props.run.workflow}</span>
        <span style={{ fg: t().text.muted }}>{SEP}</span>
        <For each={shown()}>
          {(stage, idx) => (
            <>
              <Show when={idx() > 0}>
                <span style={{ fg: t().text.muted }}>{" ─▶ "}</span>
              </Show>
              <span style={{ fg: tone(t(), stage.paused ? "pending" : stage.mark) }}>{glyph(stage, props.pulse)} </span>
              <span style={{ fg: stage.mark === "active" || stage.mark === "failed" ? t().text.base : t().text.muted }}>
                {title(stage)}
              </span>
              <Show
                when={(stage.mark === "active" || stage.paused || stage.mark === "failed") && rest(stage, props.now)}
              >
                <span style={{ fg: t().text.muted }}> {rest(stage, props.now)}</span>
              </Show>
            </>
          )}
        </For>
        <Show when={more() > 0}>
          <span style={{ fg: t().text.muted }}> +{more()}</span>
        </Show>
      </text>
      <Show when={props.hint}>
        <text wrapMode="none" flexShrink={0} fg={t().text.muted}>
          {"  "}
          {props.hint}
        </text>
      </Show>
    </box>
  )
}
