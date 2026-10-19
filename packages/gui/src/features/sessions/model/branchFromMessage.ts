import type { Block, Session } from "./session"

export function branchBlockedReason(session: Session, block: Block, canFork: boolean): string | undefined {
  if (!canFork) return "This provider cannot branch a conversation from an earlier message."
  if (session.busy) return "Wait for the current turn to finish before branching."
  if (!session.providerSessionId) return "Send a message first; the branch is created from the server session."
  if (block.attachments?.length) return "Messages with attachments cannot be edited into a branch yet."
  if (!block.providerTurnId) return "This message has no server record, so it cannot be branched."
  return undefined
}

export async function branchFromMessage(input: {
  session: Session
  blockId: string
  canFork: boolean
  fork: (before: string) => Promise<string>
  seed: Session
}): Promise<Session> {
  const idx = input.session.blocks.findIndex((block) => block.id === input.blockId && block.role === "user")
  if (idx < 0) throw new Error("That message is no longer in this conversation")
  const block = input.session.blocks[idx]
  const reason = branchBlockedReason(input.session, block, input.canFork)
  if (reason) throw new Error(reason)
  const id = await input.fork(block.providerTurnId!)
  return {
    ...input.seed,
    providerSessionId: id,
    blocks: input.session.blocks.slice(0, idx).map((prev) => ({ ...prev, providerTurnId: undefined })),
    composerSeed: block.text,
  }
}
