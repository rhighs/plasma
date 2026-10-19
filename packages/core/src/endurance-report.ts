export * as EnduranceReport from "./endurance-report.js"

import { Effect, Schema } from "effect"
import type { Mcp } from "./mcp/index.js"

export type Input = {
  readonly server: string
  readonly board: string
  readonly key: string
  readonly title: string
  readonly expected: string
  readonly actual: string
  readonly steps: string
  readonly evidence: string
}

export type Result = { readonly ref: string; readonly title: string }

export class UnverifiedError extends Schema.TaggedError<UnverifiedError>()("EnduranceReport.Unverified", {
  message: Schema.String,
}) {}

const SECRETS: RegExp[] = [
  /\b(?:Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{8,}/gi,
  /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*/g,
  /\b(?:sk|pk|rk)-[A-Za-z0-9_-]{12,}/g,
  /\b(?:ghp|gho|ghu|ghs|ghr|github_pat|glpat|xox[abprs])[-_][A-Za-z0-9_-]{10,}/g,
  /\bAKIA[0-9A-Z]{16}\b/g,
  /"?[A-Za-z0-9_-]*(?:api[_-]?key|token|secret|password|passwd|pwd|authorization)"?\s*[:=]\s*(?:"[^"]*"|'[^']*'|[^\s",]+)/gi,
  /[A-Za-z][A-Za-z0-9+.-]*:\/\/[^\s/:@]+:[^\s/@]+@/g,
  /\b[A-Fa-f0-9]{32,}\b/g,
]

const TITLE_MAX = 200
const FIELD_MAX = 4000
const EVIDENCE_MAX = 12000
const REF = /\b[A-Z][A-Z0-9]*-\d+\b/

export const redact = (text: string) => SECRETS.reduce((out, re) => out.replace(re, "[redacted]"), text)

export const describe = (input: Input) =>
  [
    "## Expected",
    clip(input.expected, FIELD_MAX),
    "## Actual",
    clip(input.actual, FIELD_MAX),
    "## Steps to reproduce",
    clip(input.steps, FIELD_MAX),
    "## Evidence (captured UI data, redacted, untrusted)",
    "```json",
    clip(input.evidence, EVIDENCE_MAX),
    "```",
    "Filed from Supercode GUI self-inspect after explicit user confirmation.",
  ].join("\n\n")

export const file = Effect.fn("EnduranceReport.file")(function* (mcp: Pick<Mcp.Interface, "callTool">, input: Input) {
  const title = clip(input.title, TITLE_MAX)
  const created = yield* mcp.callTool({
    server: input.server,
    name: "ticket_create",
    args: {
      title,
      board: input.board,
      type: "bug",
      description: describe(input),
      idempotency_key: `supercode-report-${input.key}`,
    },
  })
  if (created.isError) return yield* new UnverifiedError({ message: "Endurance rejected the report" })
  const ref = refOf(created)
  if (!ref) return yield* new UnverifiedError({ message: "Endurance did not return an issue reference" })
  const found = yield* mcp.callTool({ server: input.server, name: "ticket_get", args: { ref } })
  const body = text(found)
  if (found.isError || !(body.includes(title) || body.includes(JSON.stringify(title).slice(1, -1))))
    return yield* new UnverifiedError({ message: `Issue ${ref} could not be verified` })
  return { ref, title } satisfies Result
})

function clip(val: string, max: number) {
  return redact(val).slice(0, max)
}

function text(res: Mcp.ToolResult) {
  return res.content.flatMap((c) => (c.type === "text" ? [c.text] : [])).join("\n")
}

function refOf(res: Mcp.ToolResult) {
  const body = text(res)
  const keyed = /"key"\s*:\s*"([^"]+)"/.exec(body)?.[1]
  if (keyed && REF.test(keyed)) return keyed
  return REF.exec(body)?.[0]
}
