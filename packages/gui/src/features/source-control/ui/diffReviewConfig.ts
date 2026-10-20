import { canRunHarnessTextPrompt, runHarnessTextPrompt } from "../../../integrations/harness/core/registry"
import { BTW_HARNESSES } from "../../sessions/model/btw"
import { HARNESS_TITLE } from "../../sessions/model/session"
import type { DiffReviewConfig } from "./DiffReviewPanel"

export function harnessReviewConfig(cwd: string): DiffReviewConfig | undefined {
  if (!cwd || cwd === "~") return undefined
  const choices = BTW_HARNESSES.filter((harness) => canRunHarnessTextPrompt(harness)).map((harness) => ({
    id: harness,
    label: HARNESS_TITLE[harness],
    harness,
  }))
  if (choices.length === 0) return undefined
  return {
    choices,
    run: (req) =>
      runHarnessTextPrompt({
        harness: req.spec.harness,
        cwd,
        model: req.spec.model,
        intent: "plan",
        prompt: req.prompt,
        signal: req.signal,
        onEvent: req.onEvent,
      }),
  }
}
