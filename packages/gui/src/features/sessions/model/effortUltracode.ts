import { ULTRACODE_KEYWORD } from "./ultracode"
import { isEffortSettingId, modelEffortSetting, type AgentModel, type ModelSetting } from "./models"

export type UltracodeEffort = { on: boolean; set: (on: boolean) => void }

const option = { value: ULTRACODE_KEYWORD, label: ULTRACODE_KEYWORD }

export function withUltracodeEffort(model: AgentModel, ultracode: UltracodeEffort | undefined): AgentModel {
  if (!ultracode || model.harness !== "supercode") return model
  const effort = modelEffortSetting(model)
  if (!effort) {
    const added: ModelSetting = {
      id: "variant",
      label: "Effort",
      kind: "select",
      value: "",
      options: [{ value: "", label: "Default" }, option],
    }
    return { ...model, settings: [...(model.settings ?? []), added] }
  }
  if (effort.options.some((entry) => entry.value === option.value)) return model
  return {
    ...model,
    settings: model.settings?.map((setting) =>
      setting === effort ? { ...setting, options: [...setting.options, option] } : setting,
    ),
  }
}

export function ultracodeValues(
  model: AgentModel,
  values: Record<string, string>,
  ultracode: UltracodeEffort | undefined,
): Record<string, string> {
  if (!ultracode?.on) return values
  const effort = modelEffortSetting(model)
  return effort ? { ...values, [effort.id]: ULTRACODE_KEYWORD } : values
}

export function ultracodeSettingsChange(
  ultracode: UltracodeEffort | undefined,
  apply: (settings: Record<string, string>) => void,
): (settings: Record<string, string>) => void {
  if (!ultracode) return apply
  return (settings) => {
    const chosen = Object.entries(settings).some(([id, value]) => isEffortSettingId(id) && value === ULTRACODE_KEYWORD)
    if (chosen) return ultracode.set(true)
    if (ultracode.on) ultracode.set(false)
    apply(settings)
  }
}
