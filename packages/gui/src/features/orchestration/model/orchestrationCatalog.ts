import { HARNESSES } from "../../sessions/model/session"
import { modelsFor } from "../../sessions/model/models"
import {
  isServerHarnessReady,
  refreshServerHarnessCapabilities,
} from "../../../integrations/harness/providers/supercode/serverHarnessCapabilities"
import { refreshSupercodeCatalog } from "../../../integrations/harness/providers/supercode/supercodeCatalog"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { validateOrchestrationSettings } from "./orchestrationPlan"

const transport = createSupercodeTransport()

/** Discover worker choices only when the user sends an orchestration request. */
export async function discoverOrchestrationSettings(options?: {
  directory?: string
  refresh?: (directory: string | undefined) => Promise<void>
  available?: (harness: (typeof HARNESSES)[number], directory: string | undefined) => boolean
}) {
  await (
    options?.refresh ??
    ((directory) =>
      Promise.all([
        refreshServerHarnessCapabilities(transport, directory),
        refreshSupercodeCatalog(transport, directory),
      ]).then(() => undefined))
  )(options?.directory)
  const available =
    options?.available ?? ((harness, directory) => harness === "supercode" || isServerHarnessReady(harness, directory))
  const installed = HARNESSES.filter((harness) => available(harness, options?.directory))
  return validateOrchestrationSettings({
    maxWorkers: 2,
    choices: installed
      .filter((harness) => available(harness, options?.directory))
      .flatMap((harness) =>
        modelsFor(harness).map(({ id, name }) => ({
          harness,
          model: id,
          name,
        })),
      ),
  })
}
