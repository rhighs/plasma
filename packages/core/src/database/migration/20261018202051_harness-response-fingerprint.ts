import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261018202051_harness-response-fingerprint",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`ALTER TABLE \`harness_interaction\` ADD \`response_fingerprint\` text;`)
    })
  },
}

export default migration
