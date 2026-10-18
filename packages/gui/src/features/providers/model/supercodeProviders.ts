import { Supercode, type FormAnswer, type FormField, type IntegrationInfo } from "@supercode/client"
import {
  resolveSupercodeEndpoint,
  supercodeAuthorization,
} from "../../../integrations/harness/providers/supercode/supercodeEndpoint"
import { modelsFromCatalog } from "../../../integrations/harness/providers/supercode/supercodeCatalog"
import { setHarnessModels } from "../../sessions/model/models"

export type ProviderClient = Pick<ReturnType<typeof Supercode.make>, "integration" | "provider" | "model" | "config">
export type ConnectMethod = Exclude<IntegrationInfo["methods"][number], { type: "env" }>

export async function connectProviderClient(): Promise<ProviderClient> {
  const state = await resolveSupercodeEndpoint()
  if (!state.endpoint) {
    throw new Error(state.error ?? "Start the Supercode server with `supercode service start`, then retry.")
  }
  return Supercode.make({ baseUrl: state.endpoint.url, headers: supercodeAuthorization(state.endpoint) })
}

export async function refreshProviderModels(client: ProviderClient, directory?: string) {
  const location = directory ? { directory } : undefined
  const [providers, models] = await Promise.all([client.provider.list({ location }), client.model.list({ location })])
  setHarnessModels(
    "supercode",
    modelsFromCatalog({
      providers: providers.data.map((provider) => ({ id: provider.id, name: provider.name, models: [] })),
      models: models.data.map((model) => ({ id: model.id, providerID: model.providerID, name: model.name })),
    }),
  )
}

/** Resolve defaults and conditions in field order, just as the TUI does. */
export function providerFormAnswer(fields: readonly FormField[], values: FormAnswer): FormAnswer {
  return fields.reduce<FormAnswer>((answer, field) => {
    if (field.type === "external" || !providerFieldVisible(field, answer)) return answer
    const value = values[field.key] ?? field.default
    if (value === undefined || (value === "" && !field.required)) return answer
    return { ...answer, [field.key]: value }
  }, {})
}

export function providerFieldVisible(field: FormField, answer: FormAnswer) {
  if (field.type === "external") return true
  return (field.when ?? []).every((condition) => {
    const value = answer[condition.key]
    if (value === undefined) return false
    const equal = Array.isArray(value) ? value.includes(String(condition.value)) : value === condition.value
    return condition.op === "eq" ? equal : !equal
  })
}
