import type { SessionMessageAssistantTool } from "@supercode/client"
import { useRenderer, type JSX } from "@opentui/solid"
import { createMemo, createSignal, Show } from "solid-js"
import { clock, GLYPH, SEP } from "../../component/progress/format"
import { accent } from "../../component/progress/pipeline-view"
import { pulseAt, seconds, useNow } from "../../component/progress/pulse"
import { changes, outcome, running, target, toolMeta, verb } from "../../component/progress/verb"
import { useTheme } from "../../context/theme"
import { canonicalToolName, finiteNumber } from "../../util/tool-display"
import type { Verbosity } from "./grouping/session"
import { use } from "./render-context"

const COMPACT = new Set(["edit", "write", "patch", "shell"])

export function compactCell(name: string, verbosity: Verbosity) {
  return verbosity !== "high" && COMPACT.has(canonicalToolName(name))
}

const first = (text: string) => text.split("\n").find((line) => line.trim())?.trim() ?? ""

export function cellFailed(part: SessionMessageAssistantTool) {
  if (part.state.status === "error") return true
  const code = finiteNumber(toolMeta(part).exit)
  return canonicalToolName(part.name) === "shell" && code !== undefined && code !== 0
}

export function cellLabel(part: SessionMessageAssistantTool, fmt: (path: string) => string, now?: number) {
  const v = verb(part.name)
  const tgt = target(part, fmt)
  // A verb-less tool (a shell command) is its own label: the target starts the line, with no gap.
  const withTarget = (verbText: string) => (verbText ? (tgt ? `${verbText} ${tgt}` : verbText) : tgt)
  if (running(part))
    return now === undefined
      ? withTarget(v.ing)
      : `${withTarget(v.ing)}${SEP}${clock(now - (part.time.ran ?? part.time.created))}`
  // A command block prints its outcome under the command, so the label stays the command itself.
  const out = canonicalToolName(part.name) === "shell" ? undefined : outcome(part)
  if (part.state.status === "error") return `${withTarget(v.base)}${SEP}${first(part.state.error.message)}`
  const diff = changes(part)
  return `${withTarget(v.past)}${diff ? ` (+${diff.add} -${diff.del})` : ""}${out ? `${SEP}${out}` : ""}`
}

/** `exit 0 · 1.2s` under a command block; empty when nothing is known yet. */
export function outcomeLine(part: SessionMessageAssistantTool) {
  const out = outcome(part)
  const started = part.time.ran ?? part.time.created
  const elapsed = part.time.completed === undefined ? undefined : clock(part.time.completed - started)
  return [out, elapsed].filter(Boolean).join(SEP)
}

const MAX_TARGETS = 3

export function exploreLabel(parts: readonly SessionMessageAssistantTool[], fmt: (path: string) => string) {
  const live = parts.find(running)
  if (live) {
    const tgt = target(live, fmt)
    return `${verb(live.name).ing}${tgt ? ` ${tgt}` : ""}`
  }
  const segs: { past: string; targets: string[]; n?: number; unit: string }[] = []
  for (const part of parts) {
    const name = canonicalToolName(part.name)
    const v = verb(part.name)
    const meta = toolMeta(part)
    const n = name === "grep" ? finiteNumber(meta.matches) : name === "glob" ? finiteNumber(meta.count) : undefined
    const unit = name === "glob" ? "files" : "hits"
    const tgt = target(part, fmt)
    const last = segs.at(-1)
    if (last && last.past === v.past) {
      if (tgt && !last.targets.includes(tgt)) last.targets.push(tgt)
      if (n !== undefined) last.n = (last.n ?? 0) + n
      continue
    }
    segs.push({ past: v.past, targets: tgt ? [tgt] : [], n, unit })
  }
  return segs
    .map((seg) => {
      const shown = seg.targets.slice(0, MAX_TARGETS).join(", ")
      const more = seg.targets.length > MAX_TARGETS ? ` +${seg.targets.length - MAX_TARGETS}` : ""
      const count = seg.n === undefined ? "" : `${SEP}${seg.n} ${seg.n === 1 ? seg.unit.slice(0, -1) : seg.unit}`
      return `${seg.past}${shown ? ` ${shown}` : ""}${more}${count}`
    })
    .join(SEP)
}

export function ToolCell(props: { part: SessionMessageAssistantTool; detail: () => JSX.Element }) {
  const ctx = use()
  const theme = useTheme()
  const renderer = useRenderer()
  const [open, setOpen] = createSignal(false)
  const [hover, setHover] = createSignal(false)
  const busy = createMemo(() => running(props.part))
  const animate = () => ctx.config.animations ?? true
  const now = useNow(() => busy() && animate())
  const pulse = () => pulseAt(now(), busy() && animate())
  const failed = createMemo(() => cellFailed(props.part))
  const label = createMemo(() => cellLabel(props.part, ctx.formatPath ?? ((p) => p), animate() ? now() : undefined))
  const fg = () => (failed() ? theme.text.feedback.error.base : hover() ? theme.text.base : theme.text.activity)
  // A command owns a block: the rule marks where it starts and ends, and the outcome sits under it
  // instead of trailing the command on the same line.
  const block = createMemo(() => canonicalToolName(props.part.name) === "shell")
  const outcome = createMemo(() => outcomeLine(props.part))
  const rule = () => (failed() ? theme.text.feedback.error.base : theme.border.base)
  // Completed rows carry no glyph: only work in flight gets a marker.
  return (
    <box flexDirection="column" flexShrink={0}>
      <box
        flexDirection={block() ? "column" : "row"}
        border={block() ? ["left"] : undefined}
        borderColor={rule()}
        paddingLeft={block() ? 1 : 0}
        onMouseOver={() => setHover(true)}
        onMouseOut={() => setHover(false)}
        onMouseUp={() => {
          if (renderer.getSelection()?.getSelectedText()) return
          setOpen((val) => !val)
        }}
      >
        <box flexDirection="row">
          <Show when={busy() || failed()}>
            <text width={2} flexShrink={0} fg={busy() ? accent(theme) : fg()}>
              {failed() ? GLYPH.failed : pulse()}
            </text>
          </Show>
          <text flexGrow={1} minWidth={0} wrapMode="word" fg={fg()}>
            {label()}
          </text>
        </box>
        <Show when={block() && outcome()}>
          {(line) => (
            <text wrapMode="none" truncate fg={failed() ? theme.text.feedback.error.base : theme.text.muted}>
              {line()}
            </text>
          )}
        </Show>
      </box>
      <Show when={open()}>
        <box marginTop={1}>{props.detail()}</box>
      </Show>
    </box>
  )
}
