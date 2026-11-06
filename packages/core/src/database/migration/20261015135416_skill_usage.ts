import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261015135416_skill_usage",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`
        CREATE TABLE \`skill_usage\` (
          \`skill_id\` text PRIMARY KEY,
          \`loads\` integer DEFAULT 0 NOT NULL,
          \`last_used_at\` integer NOT NULL,
          \`last_session_id\` text NOT NULL,
          \`last_caller\` text NOT NULL
        );
      `)
    })
  },
}

export default migration
