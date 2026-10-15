export * as ContentPolicy from "./content.js"

import { Methods } from "../methods.js"

/**
 * Which relayed methods carry content, for the per-machine `metadata_only`
 * switch.
 *
 * A metadata-only machine is the honest answer for an account that wants the
 * end-to-end-encryption property before E2EE exists: the control plane still
 * routes and still sees metadata, but it refuses to relay the methods whose
 * payloads are the work itself. Everything not listed here is metadata or an
 * action — session titles, workspace paths, an interrupt — and stays
 * available, which is what keeps the product usable with the switch on.
 *
 * Adding a method to the relay allowlist is a security decision; deciding
 * whether it carries content is the second half of that decision.
 */
export const contentBearingMethods: ReadonlySet<string> = new Set(
  Object.entries(Methods.relayMethods)
    .filter(([, policy]) => policy === "content")
    .map(([method]) => method),
)

export const isContentBearing = (method: string): boolean => Methods.relayMethods[method] === "content"

/** The refusal code a client sees when policy, not the machine, declined the request. */
export const metadataOnlyCode = "metadata_only"
