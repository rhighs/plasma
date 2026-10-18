import type { BuiltinSkill } from "../../skills/model/skills"

export const PROVIDER_COMMANDS: BuiltinSkill[] = [
  {
    kind: "builtin",
    name: "models",
    invocation: "models",
    description: "Choose a model from the full catalog.",
    scope: "builtin",
    source: "supercode",
  },
  {
    kind: "builtin",
    name: "connect",
    invocation: "connect",
    description: "Connect a model provider or add a custom endpoint.",
    scope: "builtin",
    source: "supercode",
  },
]

export function providerCommand(text: string): "models" | "connect" | undefined {
  const command = text.trim().toLowerCase()
  if (command === "/models") return "models"
  if (command === "/connect") return "connect"
}
