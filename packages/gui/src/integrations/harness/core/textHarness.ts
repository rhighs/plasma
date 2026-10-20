import type { HarnessId, ServerHarnessProvider } from "../../../features/sessions/model/session"
import {
  buildThreadTitlePrompt,
  parseGeneratedSessionTitle,
  type GeneratedSessionTitle,
} from "../../../features/sessions/model/sessionTitle"
import { gitRangeContext, gitStagedContext } from "../../../platform/tauri/fs"
import {
  buildBranchNamePrompt,
  buildCommitMessagePrompt,
  buildPrContentPrompt,
  formatCommitMessage,
  parseBranchName,
  parseCommitMessage,
  parsePrContent,
  type PrContent,
} from "../../../features/source-control/model/gitText"
import { runHarnessTextPrompt } from "./registry"

const TITLE_TIMEOUT_MS = 45_000
const GIT_TIMEOUT_MS = 90_000

/**
 * Auxiliary generation uses the ordinary Supercode server session API. It
 * never starts a desktop Codex or Claude process, even when the foreground
 * conversation is a server-owned external harness.
 */
export function pickTextHarness(_preferred?: HarnessId): HarnessId {
  return "supercode"
}

export function warmupText(
  _cwd: string,
  _preferred?: HarnessId,
  _serverHarnessProvider?: ServerHarnessProvider,
): Promise<void> {
  return Promise.resolve()
}

export async function generateSessionTitle(input: {
  sessionId: string
  cwd: string
  message: string
}): Promise<GeneratedSessionTitle | null> {
  void input.sessionId
  try {
    const output = await runHarnessTextPrompt({
      harness: "supercode",
      cwd: input.cwd,
      prompt: buildThreadTitlePrompt(input.message),
      timeoutMs: TITLE_TIMEOUT_MS,
    })
    return parseGeneratedSessionTitle(output, input.message)
  } catch (error) {
    console.debug("[supercode] session title", error)
    return null
  }
}

export async function generateCommitMessage(
  cwd: string,
  _preferred?: HarnessId,
  signal?: AbortSignal,
  paths?: readonly string[],
  _serverHarnessProvider?: ServerHarnessProvider,
): Promise<string> {
  signal?.throwIfAborted()
  const context = await gitStagedContext(cwd, paths)
  signal?.throwIfAborted()
  const output = await runHarnessTextPrompt({
    harness: "supercode",
    cwd,
    prompt: buildCommitMessagePrompt({
      branch: context.branch,
      stagedSummary: context.summary,
      stagedPatch: context.patch,
    }),
    timeoutMs: GIT_TIMEOUT_MS,
    signal,
  })
  const parsed = parseCommitMessage(output)
  if (parsed) return formatCommitMessage(parsed)
  const snippet = output.trim().replace(/\s+/g, " ").slice(0, 240)
  throw new Error(
    snippet
      ? `Could not generate a commit message. Model replied: ${snippet}`
      : "Could not generate a commit message. Supercode returned no text.",
  )
}

export async function generatePrContent(
  cwd: string,
  _preferred?: HarnessId,
  _serverHarnessProvider?: ServerHarnessProvider,
): Promise<(PrContent & { base: string; head: string }) | null> {
  const range = await gitRangeContext(cwd)
  let parsed: PrContent | null = null
  try {
    const output = await runHarnessTextPrompt({
      harness: "supercode",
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
    parsed = parsePrContent(output)
  } catch (error) {
    console.debug("[supercode] pr content", error)
  }
  const title = parsed?.title || range.commitSummary.split(/\r?\n/)[0]?.trim() || `Update ${range.head}`
  return {
    title,
    body: parsed?.body || range.commitSummary.trim(),
    base: range.base,
    head: range.head,
  }
}

export async function generateBranchName(
  cwd: string,
  message: string,
  _serverHarnessProvider?: ServerHarnessProvider,
): Promise<string | null> {
  try {
    const output = await runHarnessTextPrompt({
      harness: "supercode",
      cwd,
      prompt: buildBranchNamePrompt(message),
      timeoutMs: GIT_TIMEOUT_MS,
    })
    return parseBranchName(output)
  } catch (error) {
    console.debug("[supercode] branch name", error)
    return null
  }
}
