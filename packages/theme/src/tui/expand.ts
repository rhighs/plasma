import type {
  BackgroundDefinition,
  ModeDefinition,
  StatefulColorDefinition,
  TextDefinition,
  ThemeTokensDefinition,
} from "./index.js"
import { ActionState } from "./schema.js"

export function expandTheme<Definition extends ModeDefinition>(definition: Definition): Definition {
  return {
    ...definition,
    ...expandTokens(definition),
    ...(definition["@dialog"] ? { "@dialog": expandTokens(definition["@dialog"], false) } : {}),
  }
}

export function expandTokens(definition: ThemeTokensDefinition, semanticFallbacks = true): ThemeTokensDefinition {
  return {
    ...definition,
    text: expandText(definition.text, semanticFallbacks),
    background: expandBackground(definition.background),
  }
}

export { mergeTheme } from "@supercode/schema/theme-resolve"

function expandText(definition: TextDefinition | undefined, semanticFallbacks: boolean): TextDefinition | undefined {
  if (!definition) return
  const identity = definition.identity ?? (semanticFallbacks && definition.base ? "$hue.accent.200" : undefined)
  const activity = definition.activity ?? (semanticFallbacks && definition.base ? "$hue.interactive.200" : undefined)
  return {
    ...definition,
    muted: definition.muted ?? (definition.base ? "$text.base" : undefined),
    identity,
    activity,
    attention: definition.attention ?? (semanticFallbacks && identity ? "$text.identity" : undefined),
    action: expandActions(definition.action, "text.action"),
    formfield: expandFormfield(definition.formfield, "text.formfield"),
    feedback: definition.feedback
      ? Object.fromEntries(
          Object.entries(definition.feedback).map(([kind, feedback]) => {
            return [
              kind,
              {
                ...feedback,
                muted: feedback.muted ?? (feedback.base ? `$text.feedback.${kind}.base` : undefined),
              },
            ]
          }),
        )
      : undefined,
  }
}

function expandBackground(definition: BackgroundDefinition | undefined): BackgroundDefinition | undefined {
  if (!definition) return
  return {
    ...definition,
    action: expandActions(definition.action, "background.action"),
    formfield: expandFormfield(definition.formfield, "background.formfield"),
  }
}

function expandFormfield(definition: StatefulColorDefinition | undefined, path: string) {
  if (!definition?.base) return definition
  return {
    ...definition,
    ...Object.fromEntries(
      ActionState.literals.map((state) => [`$${state}`, definition[`$${state}`] ?? `$${path}.base`]),
    ),
  }
}

function expandActions<Definition extends Partial<Record<string, StatefulColorDefinition>>>(
  definition: Definition | undefined,
  path: string,
) {
  if (!definition) return
  return Object.fromEntries(
    Object.entries(definition).map(([variant, value]) => {
      if (!value?.base) return [variant, value]
      return [
        variant,
        {
          ...value,
          ...Object.fromEntries(
            ActionState.literals.map((state) => [`$${state}`, value[`$${state}`] ?? `$${path}.${variant}.base`]),
          ),
        },
      ]
    }),
  ) as Definition
}
