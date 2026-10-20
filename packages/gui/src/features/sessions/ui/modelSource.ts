import { createContext, useContext } from "react"
import { findModel, modelsFor, resolveModel, type AgentModel } from "../model/models"
import type { HarnessId } from "../model/session"
import {
  isServerHarnessReady,
  refreshServerHarnessCapabilities,
} from "../../../integrations/harness/providers/supercode/serverHarnessCapabilities"
import { refreshSupercodeCatalog } from "../../../integrations/harness/providers/supercode/supercodeCatalog"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

/** Where the model picker gets its server-owned models and readiness. */
export type ModelSource = {
  /** Present for a remote host source. */
  id?: string
  modelsFor(harness: HarnessId): AgentModel[]
  resolve(harness: HarnessId, id?: string): AgentModel
  find(id: string): AgentModel | undefined
  available(harness: HarnessId, directory?: string): boolean
  probed(): boolean
  /** Refresh server readiness and catalogs, when the source supports it. */
  refresh(harnesses: HarnessId[], directory?: string): void
}

const transport = createSupercodeTransport()

export const LOCAL_MODEL_SOURCE: ModelSource = {
  modelsFor,
  resolve: resolveModel,
  find: findModel,
  available: (harness, directory) => harness === "supercode" || isServerHarnessReady(harness, directory),
  // Unknown server harnesses stay unavailable until the server reports them.
  probed: () => true,
  refresh: (_harnesses, directory) => {
    void refreshServerHarnessCapabilities(transport, directory)
    void refreshSupercodeCatalog(transport, directory).catch(() => undefined)
  },
}

export const ModelSourceContext = createContext<ModelSource>(LOCAL_MODEL_SOURCE)

export const useModelSource = () => useContext(ModelSourceContext)
