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
  const obj = tgt ? ` ${tgt}` : ""
  if (running(part))
    return now === undefined ? `${v.ing}${obj}` : `${v.ing}${obj}${SEP}${clock(now - (part.time.ran ?? part.time.created))}`
  const out = outcome(part)
  if (part.state.status === "error") return `${v.base}${obj}${SEP}${first(part.state.error.message)}`
  const diff = changes(part)
  return `${v.past}${obj}${diff ? ` (+${diff.add} -${diff.del})` : ""}${out ? `${SEP}${out}` : ""}`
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
  // Completed rows carry no glyph: only work in flight gets a marker.
  return (
    <box flexDirection="column" flexShrink={0}>
      <box
        flexDirection="row"
        onMouseOver={() => setHover(true)}
        onMouseOut={() => setHover(false)}
        onMouseUp={() => {
          if (renderer.getSelection()?.getSelectedText()) return
          setOpen((val) => !val)
        }}
      >
        <Show when={busy() || failed()}>
          <text width={2} flexShrink={0} fg={busy() ? accent(theme) : fg()}>
            {failed() ? GLYPH.failed : pulse()}
          </text>
        </Show>
        <text flexGrow={1} minWidth={0} wrapMode="word" fg={fg()}>
          {label()}
        </text>
      </box>
      <Show when={open()}>
        <box marginTop={1}>{props.detail()}</box>
      </Show>
    </box>
  )
}
