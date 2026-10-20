import type { EditorTraits } from "@opentui/core"

type PromptMode = "normal" | "shell"

interface PromptTraitsInput {
  mode: PromptMode
  autocompleteVisible: boolean
}

type PromptTraits = EditorTraits & {
  owner: "supercode"
  role: "prompt"
}

/** The managed textarea keymap owns `suspend`; these traits only describe capture and status. */
export function computePromptTraits(input: PromptTraitsInput): PromptTraits {
  const capture =
    input.mode === "normal"
      ? input.autocompleteVisible
        ? (["escape", "navigate", "submit", "tab"] as const)
        : (["tab"] as const)
      : undefined
  return {
    capture,
    status: input.mode === "shell" ? "SHELL" : undefined,
    owner: "supercode",
    role: "prompt",
  }
}
