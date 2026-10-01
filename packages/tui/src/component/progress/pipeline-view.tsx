import { TextAttributes, type RGBA } from "@opentui/core"
import type { WorkflowRun } from "@supercode/client"
import type { ResolvedTheme } from "@supercode/theme/tui"
import { For, Show } from "solid-js"
import { stringWidth } from "../../util/string-width"
import { clock, GLYPH, SEP, type Mark } from "./format"
import { status, title, type Stage } from "./pipeline"

export const WIDE = 90
const ARROW = " ──▶ "
const GAP = " ".repeat(stringWidth(ARROW))

export const accent = (theme: ResolvedTheme): RGBA => theme.text.activity

export function tone(theme: ResolvedTheme, mark: Mark): RGBA {
  if (mark === "active") return accent(theme)
  if (mark === "failed") return theme.text.feedback.error.base
  if (mark === "done") return theme.text.base
  return theme.text.muted
}

const pad = (text: string, width: number) => text + " ".repeat(Math.max(0, width - stringWidth(text)))

const glyph = (stage: Stage, pulse: string) =>
  stage.paused ? GLYPH.pending : stage.mark === "active" ? pulse : GLYPH[stage.mark]

const rest = (stage: Stage, now: number) => status(stage, now).split(" ").slice(1).join(" ")

export function graphWidth(stages: readonly Stage[], now: number): number {
  const cells = stages.map((s) => Math.max(stringWidth(title(s)), stringWidth(status(s, now))))
  return cells.reduce((sum, w) => sum + w, 0) + stringWidth(ARROW) * Math.max(0, cells.length - 1)
}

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

export function PipelineGraph(props: {
  theme: ResolvedTheme
  stages: readonly Stage[]
  selected: number
  width: number
  now: number
  pulse: string
  onSelect?: (idx: number) => void
}) {
  const t = () => props.theme
  const wide = () => props.width >= WIDE && graphWidth(props.stages, props.now) <= props.width
  const cells = () => props.stages.map((s) => Math.max(stringWidth(title(s)), stringWidth(status(s, props.now))))
  const nameColor = (stage: Stage, idx: number) =>
    idx === props.selected ? accent(t()) : stage.mark === "pending" ? t().text.muted : t().text.base
  return (
    <Show
      when={wide()}
      fallback={
        <box flexDirection="column" flexShrink={0}>
          <For each={props.stages}>
            {(stage, idx) => (
              <box
                height={1}
                flexDirection="row"
                backgroundColor={idx() === props.selected ? t().background.action.primary.focused : undefined}
                onMouseUp={() => props.onSelect?.(idx())}
              >
                <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
                  <span>{"  "}</span>
                  <span style={{ fg: tone(t(), stage.paused ? "pending" : stage.mark) }}>
                    {glyph(stage, props.pulse)}{" "}
                  </span>
                  <span
                    style={{
                      fg: idx() === props.selected ? t().text.action.primary.focused : nameColor(stage, idx()),
                      attributes: idx() === props.selected ? TextAttributes.BOLD : undefined,
                    }}
                  >
                    {pad(title(stage), Math.max(...props.stages.map((s) => stringWidth(title(s)))))}
                  </span>
                  <span style={{ fg: t().text.muted }}>
                    {"  "}
                    {rest(stage, props.now)}
                  </span>
                </text>
              </box>
            )}
          </For>
        </box>
      }
    >
      <box flexDirection="column" flexShrink={0}>
        <text wrapMode="none" height={1}>
          <For each={props.stages}>
            {(stage, idx) => (
              <>
                <Show when={idx() > 0}>
                  <span style={{ fg: t().text.muted }}>{ARROW}</span>
                </Show>
                <span
                  style={{
                    fg: nameColor(stage, idx()),
                    attributes: idx() === props.selected ? TextAttributes.BOLD | TextAttributes.UNDERLINE : undefined,
                  }}
                >
                  {title(stage)}
                </span>
                <span>{" ".repeat(Math.max(0, (cells()[idx()] ?? 0) - stringWidth(title(stage))))}</span>
              </>
            )}
          </For>
        </text>
        <text wrapMode="none" height={1}>
          <For each={props.stages}>
            {(stage, idx) => (
              <>
                <Show when={idx() > 0}>
                  <span>{GAP}</span>
                </Show>
                <span style={{ fg: tone(t(), stage.paused ? "pending" : stage.mark) }}>
                  {glyph(stage, props.pulse)}
                </span>
                <span style={{ fg: t().text.muted }}>
                  {pad(rest(stage, props.now) ? ` ${rest(stage, props.now)}` : "", (cells()[idx()] ?? 1) - 1)}
                </span>
              </>
            )}
          </For>
        </text>
      </box>
    </Show>
  )
}

export function stageSummary(stage: Stage, now: number): string {
  const parts = [
    title(stage),
    stage.paused
      ? "paused"
      : stage.mark === "active"
        ? "running"
        : stage.mark === "failed"
          ? "failed"
          : stage.mark === "done"
            ? "done"
            : "pending",
    stage.total > 1 ? `${stage.done}/${stage.total}` : "",
    stage.start === undefined ? "" : clock((stage.end ?? now) - stage.start),
  ]
  return parts.filter(Boolean).join(SEP)
}
