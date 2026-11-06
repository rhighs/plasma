export * as ConfigDatabase from "./database.js"

import { Schema } from "effect"
import { NonNegativeInt, optional, PositiveInt } from "../schema.js"

export const Info = Schema.Struct({
  retention_days: PositiveInt.pipe(optional).annotate({
    description: "Days a finished workflow run and its steps are kept before retention deletes them. Defaults to 30.",
  }),
  keep_recent_runs: NonNegativeInt.pipe(optional).annotate({
    description: "Newest workflow runs retention never deletes, whatever their age. Defaults to 50.",
  }),
  size_warning_mb: PositiveInt.pipe(optional).annotate({
    description:
      "Database size in MiB at which startup logs a warning naming the file, its size, and the retention policy. Defaults to 512.",
  }),
}).annotate({ identifier: "Config.Database" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
