import type { AgentModel } from "../../../../features/sessions/model/models"
import { setHarnessModels, setSupercodeCatalogError } from "../../../../features/sessions/model/models"
import type { SupercodeCatalog, SupercodeTransport } from "./supercodeTransport"

/**
 * Supercode's catalog is the server's: providers and models are whatever the
 * running server reports. Never fabricate a model while offline or loading.
 */
export function modelsFromCatalog(catalog: SupercodeCatalog): AgentModel[] {
  return catalog.models
    .map((model) => {
      const provider = catalog.providers.find((entry) => entry.id === model.providerID)
      return {
        id: `supercode:${model.providerID}/${model.id}`,
        harness: "supercode" as const,
        name: model.name,
        nativeId: model.id,
        provider: { id: model.providerID, name: provider?.name ?? model.providerID },
        contextWindow: model.contextWindow,
        settings: model.variants.length
          ? [
              {
                id: "variant",
                label: "Variant",
                kind: "select" as const,
                value:
                  catalog.defaultModel?.providerID === model.providerID && catalog.defaultModel.id === model.id
                    ? (catalog.defaultModel.variant ?? "")
                    : "",
                options: [{ value: "", label: "Default" }, ...model.variants.map((id) => ({ value: id, label: id }))],
              },
            ]
          : undefined,
      }
    })
    .sort((left, right) => left.name.localeCompare(right.name))
}

let catalogLocation: string | undefined
let refreshRevision = 0

export async function refreshSupercodeCatalog(transport: SupercodeTransport, directory?: string): Promise<void> {
  const revision = ++refreshRevision
  if (catalogLocation !== directory) {
    catalogLocation = directory
    setHarnessModels("supercode", [])
  }
  const catalog = await transport.catalog(directory).catch((error: unknown) => {
    if (revision === refreshRevision)
      setSupercodeCatalogError(error instanceof Error ? error.message : "Server model catalog unavailable")
    throw error
  })
  if (revision !== refreshRevision) return
  const models = modelsFromCatalog(catalog)
  setHarnessModels(
    "supercode",
    models,
    catalog.defaultModel ? `supercode:${catalog.defaultModel.providerID}/${catalog.defaultModel.id}` : undefined,
  )
}

export const SUPERCODE_FALLBACK_MODELS: AgentModel[] = []
