export * as ContentPolicy from "./content.js"

import { Methods } from "../methods.js"

/** Methods whose payloads are the work itself; refused on a `metadata_only` machine. */
export const contentBearingMethods: ReadonlySet<string> = new Set(
  Object.entries(Methods.relayMethods)
    .filter(([, policy]) => policy === "content")
    .map(([method]) => method),
)

export const isContentBearing = (method: string): boolean => Methods.relayMethods[method] === "content"

/** The refusal code a client sees when policy, not the machine, declined the request. */
export const metadataOnlyCode = "metadata_only"
