import type { Context, Loaded, TaskResult, VerifyResult } from "./api.js"

export const MAX_REPAIRS = 3
const MAX_EXPLORE = 4

interface Plan {
  readonly size: "small" | "medium" | "large"
  readonly summary: string
  readonly steps: readonly string[]
  readonly explore: readonly string[]
  readonly verify: readonly string[]
  readonly criteria: readonly string[]
}

interface Finding {
  readonly severity: "blocking" | "minor"
  readonly file?: string
  readonly issue: string
  readonly fix?: string
}

interface Judgement {
  readonly criterion: string
  readonly status: "met" | "unmet"
  readonly evidence: string
}

const strings = (value: unknown) =>
  Array.isArray(value) ? value.filter((item): item is string => typeof item === "string" && item.trim() !== "") : []

export function plan(value: unknown, text: string): Plan {
  const data = value && typeof value === "object" ? (value as Record<string, unknown>) : {}
  const size = data.size === "small" || data.size === "large" ? data.size : "medium"
  return {
    size,
    summary: typeof data.summary === "string" ? data.summary : text,
    steps: strings(data.steps),
    explore: strings(data.explore),
    verify: strings(data.verify),
    criteria: strings(data.criteria),
  }
}

export function findings(value: unknown): Finding[] {
  const list = Array.isArray(value)
    ? value
    : value && typeof value === "object" && Array.isArray((value as { findings?: unknown }).findings)
      ? (value as { findings: unknown[] }).findings
      : []
  return list.flatMap((item) => {
    if (!item || typeof item !== "object") return []
    const finding = item as Record<string, unknown>
    if (typeof finding.issue !== "string") return []
    return [
      {
        severity: finding.severity === "blocking" ? "blocking" : "minor",
        ...(typeof finding.file === "string" ? { file: finding.file } : {}),
        issue: finding.issue,
        ...(typeof finding.fix === "string" ? { fix: finding.fix } : {}),
      } satisfies Finding,
    ]
  })
}

export function judgements(value: unknown, criteria: readonly string[]): Judgement[] {
  const list = Array.isArray(value)
    ? value
    : value && typeof value === "object" && Array.isArray((value as { criteria?: unknown }).criteria)
      ? (value as { criteria: unknown[] }).criteria
      : []
  const found = new Map<string, Judgement>()
  for (const item of list) {
    if (!item || typeof item !== "object") continue
    const entry = item as Record<string, unknown>
    if (typeof entry.criterion !== "string" || !criteria.includes(entry.criterion)) continue
    found.set(entry.criterion, {
      criterion: entry.criterion,
      status: entry.status === "met" ? "met" : "unmet",
      evidence: typeof entry.evidence === "string" ? entry.evidence : "",
    })
  }
  return criteria.map(
    (criterion) => found.get(criterion) ?? { criterion, status: "unmet", evidence: "The reviewer did not assess it." },
  )
}

const bullets = (items: readonly string[]) => items.map((item) => `- ${item}`).join("\n")

function failures(result: VerifyResult) {
  return result.checks
    .filter((check) => !check.ok)
    .map((check) => `$ ${check.command}\n(exit ${check.code})\n${check.output}`)
    .join("\n\n")
}

// Each verify step fails when a check fails, so a resumed or retried run checks again instead of replaying it.
const verifyAll = async (ctx: Context, id: string, trusted: readonly string[], proposed: readonly string[]) => {
  const first = trusted.length ? await ctx.verify({ id: `${id}.trusted`, commands: trusted }) : undefined
  if (first && !first.ok) return first
  const second = proposed.length
    ? await ctx.verify({ id: `${id}.proposed`, commands: proposed, proposed: true })
    : undefined
  return {
    ok: (first?.ok ?? true) && (second?.ok ?? true),
    checks: [...(first?.checks ?? []), ...(second?.checks ?? [])],
  } satisfies VerifyResult
}

const NO_OBJECTIVE =
  "Say what to do: start the ultra workflow with a task from the command palette, or set a goal with /goal first."

/**
 * Plans, explores independent questions in parallel, implements, verifies with bounded repair, reviews, fixes
 * blocking findings and checks acceptance criteria. Small tasks skip exploration and review. Every stage is a
 * persisted step, so pausing, restarting or retrying resumes at the first unfinished one.
 */
export const Ultra: Loaded = {
  name: "ultra",
  source: "builtin",
  description: "Plan, explore, implement, verify, review and fix a coding task, sized to the task.",
  inputRequired: NO_OBJECTIVE,
  run: async (ctx) => {
    const objective = ctx.input.trim() || ctx.goal?.text
    if (!objective) return ctx.fail(NO_OBJECTIVE)
    const given = ctx.goal?.criteria ?? []

    ctx.phase("Plan")
    const planned = await ctx.task({
      id: "plan",
      title: "Plan",
      agent: "planner",
      model: "strong",
      json: true,
      prompt: [
        "Plan this coding task. Inspect the repository as needed; do not change anything.",
        "",
        `Task: ${objective}`,
        ...(given.length ? ["", "Acceptance criteria:", bullets(given)] : []),
        ...(ctx.verifyCommands.length ? ["", "Configured verification commands:", bullets(ctx.verifyCommands)] : []),
        "",
        "Reply with only a JSON object:",
        `{"size": "small" | "medium" | "large", "summary": string, "steps": string[], "explore": string[], "verify": string[], "criteria": string[]}`,
        "- size: small for a local change a single agent can make directly.",
        `- explore: up to ${MAX_EXPLORE} independent read-only questions worth answering in parallel before implementing. Empty for small tasks.`,
        "- verify: shell commands that check the change (tests, type check, lint), cheapest first. Only commands this repository supports.",
        given.length ? "- criteria: []" : "- criteria: 1-5 concrete, checkable acceptance criteria for the task.",
      ].join("\n"),
    })
    const shape = plan(planned.data, planned.text)
    const criteria = given.length ? given : shape.criteria
    ctx.log(`Planned a ${shape.size} task: ${shape.summary}`)

    const explored =
      shape.size === "small" || shape.explore.length === 0
        ? []
        : await (async () => {
            ctx.phase("Explore")
            const questions = shape.explore.slice(0, MAX_EXPLORE)
            const results = await ctx.parallel(
              questions.map(
                (question, index) => () =>
                  ctx.task({
                    id: `explore.${index}`,
                    title: `Explore: ${question.slice(0, 60)}`,
                    agent: "explore",
                    model: "fast",
                    prompt: `${question}\n\nContext: this informs the task "${objective}". Report concrete file paths and facts.`,
                    optional: true,
                  }),
              ),
            )
            return results.flatMap((result, index) =>
              result.status === "completed" ? [`### ${questions[index]}\n${result.text}`] : [],
            )
          })()

    ctx.phase("Implement")
    const implemented = await ctx.task({
      id: "implement",
      title: "Implement",
      agent: "general",
      model: "strong",
      prompt: [
        `Implement this task: ${objective}`,
        "",
        `Plan: ${shape.summary}`,
        ...(shape.steps.length ? [bullets(shape.steps)] : []),
        ...(criteria.length ? ["", "Acceptance criteria:", bullets(criteria)] : []),
        ...(explored.length ? ["", "Findings from exploration:", ...explored] : []),
        "",
        "Make the smallest complete change. Run the relevant checks yourself before you finish, and end with a short summary of what changed.",
      ].join("\n"),
    })

    ctx.phase("Verify")
    const trusted = ctx.verifyCommands
    const proposed = shape.verify.filter((command) => !trusted.includes(command))
    const checked = trusted.length + proposed.length > 0
    let verified: VerifyResult = checked
      ? await verifyAll(ctx, "verify.0", trusted, proposed)
      : { ok: true, checks: [] }
    if (!checked) ctx.log("No verification commands are configured or proposed; set workflow.verify to add some.")
    let repairs = 0
    let last: TaskResult = implemented
    while (!verified.ok && repairs < MAX_REPAIRS) {
      repairs++
      last = await ctx.task({
        id: `repair.${repairs}`,
        title: `Repair ${repairs}/${MAX_REPAIRS}`,
        agent: "general",
        continue: implemented,
        prompt: [
          "Verification failed. Fix the cause, not the check.",
          "",
          failures(verified),
          "",
          "End with a short summary of the fix.",
        ].join("\n"),
      })
      verified = await verifyAll(ctx, `verify.${repairs}`, trusted, proposed)
    }
    if (!verified.ok)
      return ctx.fail(`Verification still fails after ${MAX_REPAIRS} repairs:\n${failures(verified).slice(0, 2000)}`)

    let review = "Skipped for a small task."
    if (shape.size !== "small") {
      ctx.phase("Review")
      const reviewed = await ctx.task({
        id: "review",
        title: "Review",
        agent: "review",
        model: "strong",
        json: true,
        prompt: [
          `Review the uncommitted changes for this task: ${objective}`,
          ...(criteria.length ? ["", "Acceptance criteria:", bullets(criteria)] : []),
          "",
          "Inspect the diff (git diff, git status) and the surrounding code. Report correctness, safety and missing-case problems only, not style.",
          `Reply with only a JSON object: {"findings": [{"severity": "blocking" | "minor", "file": string, "issue": string, "fix": string}]}`,
          "Mark a finding blocking only when the change is wrong or incomplete without fixing it.",
        ].join("\n"),
        optional: true,
      })
      const found = reviewed.status === "completed" ? findings(reviewed.data) : []
      const blocking = found.filter((finding) => finding.severity === "blocking")
      review =
        reviewed.status !== "completed"
          ? `Review did not finish: ${reviewed.error ?? reviewed.status}`
          : `${found.length} finding(s), ${blocking.length} blocking.`
      if (blocking.length > 0) {
        ctx.phase("Fix")
        last = await ctx.task({
          id: "fix",
          title: "Fix review findings",
          agent: "general",
          continue: implemented,
          prompt: [
            "A reviewer found blocking problems in your change. Fix each one:",
            ...blocking.map(
              (finding) =>
                `- ${finding.file ? `${finding.file}: ` : ""}${finding.issue}${finding.fix ? ` (suggested: ${finding.fix})` : ""}`,
            ),
            "",
            "End with a short summary of the fixes.",
          ].join("\n"),
        })
        if (checked) {
          verified = await verifyAll(ctx, "verify.final", trusted, proposed)
          if (!verified.ok)
            return ctx.fail(`Verification fails after the review fixes:\n${failures(verified).slice(0, 2000)}`)
        }
      }
    }

    const assessed: Judgement[] = []
    if (criteria.length > 0) {
      ctx.phase("Acceptance")
      const judged = await ctx.task({
        id: "acceptance",
        title: "Check acceptance criteria",
        agent: "review",
        model: "standard",
        json: true,
        prompt: [
          `Check whether the current code meets each acceptance criterion for: ${objective}`,
          "",
          bullets(criteria),
          "",
          `Verification: ${checked ? (verified.ok ? "all checks pass" : "failing") : "no commands"}.`,
          ...verified.checks.map((check) => `- ${check.command}: exit ${check.code}`),
          "",
          "Cite concrete evidence (files, tests, command output). Reply with only a JSON object:",
          `{"criteria": [{"criterion": string (verbatim), "status": "met" | "unmet", "evidence": string}]}`,
        ].join("\n"),
        optional: true,
      })
      for (const judgement of judgements(judged.data, criteria)) {
        assessed.push(judgement)
        await ctx.criterion({ text: judgement.criterion, status: judgement.status, evidence: judgement.evidence })
      }
    }

    const unmet = assessed.filter((judgement) => judgement.status === "unmet")
    const summary = [
      `Ultra finished: ${objective}`,
      `- Plan: ${shape.size}; ${shape.summary}`,
      `- Exploration: ${explored.length} parallel finding(s)`,
      `- Verification: ${checked ? verified.checks.map((check) => `${check.command} ${check.ok ? "ok" : "failed"}`).join(", ") : "no commands"}${repairs ? ` after ${repairs} repair(s)` : ""}`,
      `- Review: ${review}`,
      ...(assessed.length
        ? [
            `- Acceptance: ${assessed.length - unmet.length}/${assessed.length} met${unmet.length ? `; unmet: ${unmet.map((item) => item.criterion).join("; ")}` : ""}`,
          ]
        : []),
      "",
      last.text.slice(0, 1500),
    ].join("\n")
    await ctx.message("owner", summary)
    return {
      summary: shape.summary,
      size: shape.size,
      repairs,
      verified: verified.ok,
      criteria: assessed,
    }
  },
}
