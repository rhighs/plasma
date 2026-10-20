import type { Block } from "./session"

const LEGACY_COMMAND = /^\s*\/(?:operator|assistant|supercode)(?=\s|$)\s*/i

/** Recognize pre-retirement app turns so saved transcripts remain readable. */
export function isOperatorUserTurn(block: Block): boolean {
  return (
    block.role === "user" &&
    !block.draft &&
    !block.internal &&
    // This persisted field keeps its original name for saved session compatibility.
    (block.supercode === true || LEGACY_COMMAND.test(block.text))
  )
}

/** Render a saved app turn without its retired command prefix. */
export function operatorUserPrompt(block: Block): string {
  const legacy = block.text.match(LEGACY_COMMAND)
  if (!legacy) return block.text
  return block.text.slice(legacy[0].length).trim() || "Continue this conversation."
}
