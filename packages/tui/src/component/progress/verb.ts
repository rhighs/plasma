import type { SessionMessageAssistantTool, SessionMessageInfo } from "@supercode/client"
import { canonicalToolName, finiteNumber, primitiveInputSummary } from "../../util/tool-display"
import { isRecord } from "../../util/record"

type Verb = { past: string; ing: string; base: string }

const VERBS: Record<string, Verb> = {
  read: { past: "Read", ing: "reading", base: "Read" },
  edit: { past: "Edited", ing: "editing", base: "Edit" },
  write: { past: "Wrote", ing: "writing", base: "Write" },
  patch: { past: "Patched", ing: "patching", base: "Patch" },
  // The command is the label: "Ran <command>" only restates the block it sits in.
  shell: { past: "", ing: "running", base: "" },
  grep: { past: "Searched", ing: "searching", base: "Search" },
  glob: { past: "Found", ing: "finding", base: "Find" },
  webfetch: { past: "Fetched", ing: "fetching", base: "Fetch" },
  websearch: { past: "Searched web", ing: "searching web", base: "Search web" },
  subagent: { past: "Delegated", ing: "delegating", base: "Delegate" },
  skill: { past: "Loaded skill", ing: "loading skill", base: "Load skill" },
  question: { past: "Asked", ing: "asking", base: "Ask" },
  execute: { past: "Ran code", ing: "running code", base: "Run code" },
}

export function verb(name: string): Verb {
  const key = canonicalToolName(name)
  return VERBS[key] ?? { past: key, ing: `running ${key}`, base: key }
}

const str = (val: unknown) => (typeof val === "string" && val ? val : undefined)

export function toolInput(part: SessionMessageAssistantTool): Record<string, unknown> {
  return typeof part.state.input === "string" ? {} : part.state.input
}

export function toolMeta(part: SessionMessageAssistantTool): Record<string, unknown> {
  if (part.state.status === "streaming") return {}
  return isRecord(part.state.metadata) ? part.state.metadata : {}
}

export function patchTargets(input: Record<string, unknown>): string[] {
  const text = str(input.patchText)
  if (!text) return []
  return [...text.matchAll(/\*\*\* (?:Add|Update|Delete) File: ([^\r\n]+)/g)].map((m) => m[1]!.trim())
}

export function target(part: SessionMessageAssistantTool, fmt: (path: string) => string): string {
  const input = toolInput(part)
  const name = canonicalToolName(part.name)
  const path = str(input.path) ?? str(input.filePath)
  if (name === "read" || name === "edit" || name === "write") return path ? fmt(path) : ""
  if (name === "shell") return (str(input.command) ?? "").split("\n")[0]!.trim()
  if (name === "grep" || name === "glob") return str(input.pattern) ? `"${input.pattern}"` : ""
  if (name === "webfetch") return str(input.url) ?? ""
  if (name === "websearch") return str(input.query) ? `"${input.query}"` : ""
  if (name === "subagent") return str(input.description) ?? ""
  if (name === "skill") return str(input.name) ?? ""
  if (name === "patch") {
    const meta = toolMeta(part)
    const files = Array.isArray(meta.files)
      ? meta.files.flatMap((f) =>
          isRecord(f) && str(f.file ?? f.relativePath) ? [String(f.file ?? f.relativePath)] : [],
        )
      : []
    return (files.length ? files : patchTargets(input)).map(fmt).join(", ")
  }
  return primitiveInputSummary(input).replace(/\s+/g, " ")
}

export function changes(part: SessionMessageAssistantTool): { add: number; del: number } | undefined {
  const name = canonicalToolName(part.name)
  const meta = toolMeta(part)
  if (name === "write") {
    const content = str(toolInput(part).content)
    return content === undefined ? undefined : { add: content.split("\n").length, del: 0 }
  }
  if (name !== "edit" && name !== "patch") return undefined
  if (!Array.isArray(meta.files)) return undefined
  return meta.files.reduce<{ add: number; del: number }>(
    (acc, f) =>
      isRecord(f)
        ? { add: acc.add + (finiteNumber(f.additions) ?? 0), del: acc.del + (finiteNumber(f.deletions) ?? 0) }
        : acc,
    { add: 0, del: 0 },
  )
}

export function outcome(part: SessionMessageAssistantTool): string | undefined {
  const name = canonicalToolName(part.name)
  const meta = toolMeta(part)
  if (name === "shell") {
    if (str(meta.shellID) && part.state.status === "completed" && meta.exit === undefined) return "background"
    const code = finiteNumber(meta.exit)
    return code === undefined ? undefined : `exit ${code}`
  }
  if (name === "grep") {
    const n = finiteNumber(meta.matches)
    return n === undefined ? undefined : `${n} ${n === 1 ? "hit" : "hits"}`
  }
  if (name === "glob") {
    const n = finiteNumber(meta.count)
    return n === undefined ? undefined : `${n} ${n === 1 ? "file" : "files"}`
  }
  return undefined
}

export function running(part: SessionMessageAssistantTool) {
  return part.state.status === "running" || part.state.status === "streaming"
}

export function activity(messages: readonly SessionMessageInfo[], fmt: (path: string) => string): string | undefined {
  const last = messages.findLast((msg) => msg.type === "assistant")
  if (last?.type !== "assistant" || last.time.completed !== undefined) return undefined
  const tool = last.content.findLast((part) => part.type === "tool" && running(part))
  if (tool?.type === "tool") {
    const tgt = target(tool, fmt)
    return `${verb(tool.name).ing}${tgt ? ` ${tgt}` : ""}`
  }
  const part = last.content.at(-1)
  if (part?.type === "reasoning") return "thinking"
  if (part?.type === "text") return "responding"
  return "working"
}

/** The live line's activity slot while a step waits out retry backoff. */
export function retryActivity(retry: { attempt: number; at: number }, now: number) {
  const seconds = Math.max(0, Math.ceil((retry.at - now) / 1_000))
  return seconds > 0 ? `Retrying in ${seconds}s · attempt ${retry.attempt}` : `Retry due · attempt ${retry.attempt}`
}

export function outputTokens(messages: readonly SessionMessageInfo[]): number {
  return messages.reduce(
    (sum, msg) => (msg.type === "assistant" && msg.tokens ? sum + msg.tokens.output + msg.tokens.reasoning : sum),
    0,
  )
}
