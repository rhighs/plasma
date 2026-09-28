import type { IntegrationInfo } from "@supercode/client"

export function hasConnectedProvider(
  integrations: readonly Pick<IntegrationInfo, "connections">[],
  models: readonly unknown[] = [],
) {
  return models.length > 0 || integrations.some((integration) => integration.connections.length > 0)
}
