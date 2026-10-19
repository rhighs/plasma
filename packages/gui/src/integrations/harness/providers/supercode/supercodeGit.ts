import { gitRangeContext, gitStagedContext } from "../../../../platform/tauri/fs"
import {
  buildBranchNamePrompt,
  buildCommitMessagePrompt,
  buildPrContentPrompt,
  formatCommitMessage,
  parseBranchName,
  parseCommitMessage,
  parsePrContent,
  type PrContent,
} from "../../../../features/source-control/model/gitText"
import type { TextPromptInput } from "../../core/registry"

const GIT_TIMEOUT_MS = 90_000

type Run = (input: TextPromptInput) => Promise<string>

export function createSupercodeGit(run: Run) {
  return {
    async generateCommitMessage(cwd: string, signal?: AbortSignal, paths?: readonly string[]): Promise<string> {
      signal?.throwIfAborted()
      const ctx = await gitStagedContext(cwd, paths)
      signal?.throwIfAborted()
      const out = await run({
        cwd,
        prompt: buildCommitMessagePrompt({
          branch: ctx.branch,
          stagedSummary: ctx.summary,
          stagedPatch: ctx.patch,
        }),
        timeoutMs: GIT_TIMEOUT_MS,
        signal,
      })
      const parsed = parseCommitMessage(out)
      if (parsed) return formatCommitMessage(parsed)
      const snippet = out.trim().replace(/\s+/g, " ").slice(0, 240)
      throw new Error(
        snippet
          ? `Could not generate a commit message. Model replied: ${snippet}`
          : "Could not generate a commit message. The Supercode server returned no text.",
      )
    },
    async generatePrContent(cwd: string): Promise<(PrContent & { base: string; head: string }) | null> {
      const range = await gitRangeContext(cwd)
      const parsed = await run({
        cwd,
        prompt: buildPrContentPrompt({
          baseBranch: range.base,
          headBranch: range.head,
          commitSummary: range.commitSummary,
          diffSummary: range.diffSummary,
          diffPatch: range.diffPatch,
        }),
        timeoutMs: GIT_TIMEOUT_MS,
      })
        .then(parsePrContent)
        .catch(() => null)
      return {
        title: parsed?.title || range.commitSummary.split(/\r?\n/)[0]?.trim() || `Update ${range.head}`,
        body: parsed?.body || range.commitSummary.trim(),
        base: range.base,
        head: range.head,
      }
    },
    async generateBranchName(cwd: string, message: string): Promise<string | null> {
      return run({ cwd, prompt: buildBranchNamePrompt(message), timeoutMs: GIT_TIMEOUT_MS })
        .then(parseBranchName)
        .catch(() => null)
    },
  }
}
