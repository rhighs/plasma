import type { SharedV3ProviderMetadata } from "@ai-sdk/provider"

/** Provider-specific metadata captured from responses, keyed by provider id. */
export type MetadataExtractor = {
  /** Metadata from a complete, non-streaming response. */
  extractMetadata: ({ parsedBody }: { parsedBody: unknown }) => Promise<SharedV3ProviderMetadata | undefined>

  /** Accumulates metadata across the chunks of one stream. */
  createStreamExtractor: () => {
    processChunk(parsedChunk: unknown): void

    /** Metadata after the last chunk, or undefined when none was captured. */
    buildMetadata(): SharedV3ProviderMetadata | undefined
  }
}
