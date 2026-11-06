import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261026120000_plasma_stored_refs",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(
        `UPDATE \`channel\` SET \`rule_ref\` = 'plasma' || substr(\`rule_ref\`, 10) WHERE \`rule_ref\` LIKE 'supercode.%'`,
      )
    })
  },
}

export default migration
