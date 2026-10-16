import type { AgentModel } from "../../../../features/sessions/model/models";
import { setHarnessModels } from "../../../../features/sessions/model/models";
import type { SupercodeCatalog, SupercodeTransport } from "./supercodeTransport";

/**
 * Supercode's catalog is the server's: providers and models are whatever the
 * running server reports. The baked-in catalog is only a fallback for the
 * first paint before a catalog has loaded.
 */
export function modelsFromCatalog(catalog: SupercodeCatalog): AgentModel[] {
  return catalog.models
    .map((model) => {
      const provider = catalog.providers.find((entry) => entry.id === model.providerID);
      return {
        id: `supercode:${model.providerID}/${model.id}`,
        harness: "supercode" as const,
        name: model.name,
        nativeId: model.id,
        provider: { id: model.providerID, name: provider?.name ?? model.providerID },
      };
    })
    .sort((left, right) => left.name.localeCompare(right.name));
}

export async function refreshSupercodeCatalog(transport: SupercodeTransport): Promise<void> {
  const catalog = await transport.catalog();
  const models = modelsFromCatalog(catalog);
  if (models.length > 0) setHarnessModels("supercode", models);
}

export const SUPERCODE_FALLBACK_MODELS: AgentModel[] = [
  {
    id: "supercode:default",
    harness: "supercode",
    name: "Server default",
    nativeId: "default",
  },
];
