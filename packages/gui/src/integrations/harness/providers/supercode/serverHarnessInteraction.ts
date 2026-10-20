import type { UserQuestionPrompt } from "../../../../features/sessions/model/userQuestion"

export function serverHarnessPresentationRequestID(interactionID: string): number {
  let hash = 2_166_136_261
  for (const character of interactionID) {
    hash = Math.imul(hash ^ character.charCodeAt(0), 16_777_619)
  }
  return (hash >>> 0) % 2_147_483_647 || 1
}

/** Turn a provider-neutral server question into the GUI's text-answer form. */
export function serverHarnessQuestionPrompt(input: {
  requestId: number
  interactionID: string
  prompt: string
}): UserQuestionPrompt {
  return {
    requestId: input.requestId,
    title: input.prompt,
    questions: [
      {
        id: input.interactionID,
        prompt: input.prompt,
        multiSelect: false,
        allowCustom: true,
        options: [],
      },
    ],
  }
}
