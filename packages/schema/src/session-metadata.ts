import { Schema } from "effect"

/** Host-supplied Session annotations, opaque to core except `goal`. Children and forks inherit them unless overridden. */
export const SessionMetadata = Schema.Record(Schema.String, Schema.Json).annotate({
  identifier: "Session.Metadata",
})
export type SessionMetadata = typeof SessionMetadata.Type
