export const meta = {
  name: "ultra",
  description: "Plan, explore, implement, verify, review and fix a coding task, sized to the task.",
  whenToUse: "A coding task worth planning, verifying and reviewing rather than doing inline.",
  phases: [
    { title: "Plan" },
    { title: "Explore" },
    { title: "Implement" },
    { title: "Verify" },
    { title: "Review" },
    { title: "Fix" },
    { title: "Acceptance" },
  ],
}

const MAX_REPAIRS = 3
const MAX_EXPLORE = 4
const objective = (typeof args === "string" ? args : (args && (args.input || args.task || args.objective)) || "").trim()
if (!objective) throw new Error("Start the ultra workflow with a task: pass it as args (a string or {input}).")
const given = Array.isArray(args && args.criteria) ? args.criteria : []
const commands = Array.isArray(args && args.verify) ? args.verify : []
const bullets = (items) => items.map((item) => `- ${item}`).join("\n")
const strings = (v) => (Array.isArray(v) ? v.filter((x) => typeof x === "string" && x.trim() !== "") : [])

phase("Plan")
const planned = await agent(
  [
    "Plan this coding task. Inspect the repository as needed; do not change anything.",
    "",
    `Task: ${objective}`,
    ...(given.length ? ["", "Acceptance criteria:", bullets(given)] : []),
    ...(commands.length ? ["", "Configured verification commands:", bullets(commands)] : []),
    "",
    "- size: small for a local change a single agent can make directly.",
    `- explore: up to ${MAX_EXPLORE} independent read-only questions worth answering in parallel before implementing. Empty for small tasks.`,
    "- verify: shell commands that check the change (tests, type check, lint), cheapest first. Only commands this repository supports.",
    given.length ? "- criteria: []" : "- criteria: 1-5 concrete, checkable acceptance criteria for the task.",
  ].join("\n"),
  {
    label: "Plan",
    model: "strong",
    schema: {
      type: "object",
      required: ["size", "summary", "steps", "explore", "verify", "criteria"],
      properties: {
        size: { type: "string", enum: ["small", "medium", "large"] },
        summary: { type: "string" },
        steps: { type: "array", items: { type: "string" } },
        explore: { type: "array", items: { type: "string" } },
        verify: { type: "array", items: { type: "string" } },
        criteria: { type: "array", items: { type: "string" } },
      },
    },
  },
)
const criteria = given.length ? given : strings(planned.criteria)
const checks = [...commands, ...strings(planned.verify).filter((c) => !commands.includes(c))]
log(`Planned a ${planned.size} task: ${planned.summary}`)

let explored = []
if (planned.size !== "small" && strings(planned.explore).length) {
  phase("Explore")
  const questions = strings(planned.explore).slice(0, MAX_EXPLORE)
  const answers = await parallel(
    questions.map((question) => () =>
      agent(
        `${question}\n\nContext: this informs the task "${objective}". Report concrete file paths and facts. Do not change any files.`,
        { label: `Explore: ${question.slice(0, 60)}`, model: "fast", agentType: "explore" },
      ),
    ),
  )
  explored = answers.flatMap((text, i) => (text === null ? [] : [`### ${questions[i]}\n${text}`]))
}

phase("Implement")
let last = await agent(
  [
    `Implement this task: ${objective}`,
    "",
    `Plan: ${planned.summary}`,
    ...(strings(planned.steps).length ? [bullets(strings(planned.steps))] : []),
    ...(criteria.length ? ["", "Acceptance criteria:", bullets(criteria)] : []),
    ...(explored.length ? ["", "Findings from exploration:", ...explored] : []),
    "",
    "Make the smallest complete change. Run the relevant checks yourself before you finish, and end with a short summary of what changed.",
  ].join("\n"),
  { label: "Implement", model: "strong" },
)

const VERIFY = {
  type: "object",
  required: ["ok", "checks"],
  properties: {
    ok: { type: "boolean" },
    checks: {
      type: "array",
      items: {
        type: "object",
        required: ["command", "ok", "output"],
        properties: { command: { type: "string" }, ok: { type: "boolean" }, output: { type: "string" } },
      },
    },
  },
}
const verify = (label) =>
  agent(
    [
      "Run each command below from the repository root, in order, and report its result. Do not change any files.",
      "",
      bullets(checks),
      "",
      "ok is true only when every command exits 0. Keep each output to the failing lines.",
    ].join("\n"),
    { label, model: "fast", schema: VERIFY },
  )
const failures = (v) =>
  v.checks
    .filter((c) => !c.ok)
    .map((c) => `$ ${c.command}\n${c.output}`)
    .join("\n\n")

let verified = { ok: true, checks: [] }
let repairs = 0
if (checks.length) {
  phase("Verify")
  verified = await verify("Verify")
  while (!verified.ok && repairs < MAX_REPAIRS) {
    repairs++
    last = await agent(
      [
        `You are repairing the implementation of: ${objective}`,
        "Verification failed. Fix the cause, not the check.",
        "",
        failures(verified),
        "",
        "End with a short summary of the fix.",
      ].join("\n"),
      { label: `Repair ${repairs}/${MAX_REPAIRS}`, model: "strong" },
    )
    verified = await verify(`Verify after repair ${repairs}`)
  }
  if (!verified.ok)
    throw new Error(`Verification still fails after ${MAX_REPAIRS} repairs:\n${failures(verified).slice(0, 2000)}`)
} else {
  log("No verification commands were configured or proposed.")
}

let review = "Skipped for a small task."
if (planned.size !== "small") {
  phase("Review")
  const reviewed = await agent(
    [
      `Review the uncommitted changes for this task: ${objective}`,
      ...(criteria.length ? ["", "Acceptance criteria:", bullets(criteria)] : []),
      "",
      "Inspect the diff (git diff, git status) and the surrounding code without changing any files. Report correctness, safety and missing-case problems only, not style.",
      "Mark a finding blocking only when the change is wrong or incomplete without fixing it.",
    ].join("\n"),
    {
      label: "Review",
      model: "strong",
      schema: {
        type: "object",
        required: ["findings"],
        properties: {
          findings: {
            type: "array",
            items: {
              type: "object",
              required: ["severity", "issue"],
              properties: {
                severity: { type: "string", enum: ["blocking", "minor"] },
                file: { type: "string" },
                issue: { type: "string" },
                fix: { type: "string" },
              },
            },
          },
        },
      },
    },
  ).catch((e) => ({ error: String(e && e.message ? e.message : e), findings: [] }))
  const blocking = reviewed.findings.filter((f) => f.severity === "blocking")
  review = reviewed.error
    ? `Review did not finish: ${reviewed.error}`
    : `${reviewed.findings.length} finding(s), ${blocking.length} blocking.`
  if (blocking.length) {
    phase("Fix")
    last = await agent(
      [
        `A reviewer found blocking problems in the change for: ${objective}. Fix each one:`,
        ...blocking.map((f) => `- ${f.file ? `${f.file}: ` : ""}${f.issue}${f.fix ? ` (suggested: ${f.fix})` : ""}`),
        "",
        "End with a short summary of the fixes.",
      ].join("\n"),
      { label: "Fix review findings", model: "strong" },
    )
    if (checks.length) {
      verified = await verify("Verify after fixes")
      if (!verified.ok) throw new Error(`Verification fails after the review fixes:\n${failures(verified).slice(0, 2000)}`)
    }
  }
}

let assessed = []
if (criteria.length) {
  phase("Acceptance")
  const judged = await agent(
    [
      `Check whether the current code meets each acceptance criterion for: ${objective}. Do not change any files.`,
      "",
      bullets(criteria),
      "",
      `Verification: ${checks.length ? (verified.ok ? "all checks pass" : "failing") : "no commands"}.`,
      "Cite concrete evidence (files, tests, command output). Copy each criterion verbatim.",
    ].join("\n"),
    {
      label: "Check acceptance criteria",
      model: "standard",
      schema: {
        type: "object",
        required: ["criteria"],
        properties: {
          criteria: {
            type: "array",
            items: {
              type: "object",
              required: ["criterion", "status", "evidence"],
              properties: {
                criterion: { type: "string" },
                status: { type: "string", enum: ["met", "unmet"] },
                evidence: { type: "string" },
              },
            },
          },
        },
      },
    },
  ).catch(() => ({ criteria: [] }))
  assessed = criteria.map(
    (c) =>
      judged.criteria.find((j) => j.criterion === c) ?? {
        criterion: c,
        status: "unmet",
        evidence: "The reviewer did not assess it.",
      },
  )
}

const unmet = assessed.filter((j) => j.status === "unmet")
return {
  summary: [
    `Ultra finished: ${objective}`,
    `- Plan: ${planned.size}; ${planned.summary}`,
    `- Exploration: ${explored.length} parallel finding(s)`,
    `- Verification: ${checks.length ? verified.checks.map((c) => `${c.command} ${c.ok ? "ok" : "failed"}`).join(", ") : "no commands"}${repairs ? ` after ${repairs} repair(s)` : ""}`,
    `- Review: ${review}`,
    ...(assessed.length
      ? [`- Acceptance: ${assessed.length - unmet.length}/${assessed.length} met${unmet.length ? `; unmet: ${unmet.map((j) => j.criterion).join("; ")}` : ""}`]
      : []),
    "",
    last.slice(0, 1500),
  ].join("\n"),
  size: planned.size,
  repairs,
  verified: verified.ok,
  criteria: assessed,
}
