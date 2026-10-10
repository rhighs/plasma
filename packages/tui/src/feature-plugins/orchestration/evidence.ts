import type { TaskInfo, WorkflowStep } from "@supercode/client"

export type Unit = { step: WorkflowStep; task?: TaskInfo }

export const lines = (text: string | undefined, n: number) =>
  (text ?? "")
    .trim()
    .split("\n")
    .filter((line) => line.trim())
    .slice(0, n)

/** The evidence text a step carries: its error, or its result (task text, step text or verify checks). */
export function resultText(unit: Unit): string | undefined {
  if (unit.step.error) return unit.step.error
  if (unit.task?.error) return unit.task.error
  if (unit.task?.result) return unit.task.result
  const res = unit.step.result
  if (res && typeof res === "object" && "text" in res && typeof res.text === "string") return res.text
  if (res && typeof res === "object" && "checks" in res && Array.isArray(res.checks))
    return res.checks
      .map(
        (c: { command?: string; ok?: boolean; code?: number }) => `${c.ok ? "✓" : "×"} ${c.command} · exit ${c.code}`,
      )
      .join("\n")
  return undefined
}
