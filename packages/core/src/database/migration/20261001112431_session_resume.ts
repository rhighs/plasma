import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261001112431_session_resume",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`ALTER TABLE \`session_v2\` ADD \`resume_requester_id\` text;`)
      yield* tx.run(`ALTER TABLE \`session_v2\` ADD \`resume_task_id\` text;`)
    })
  },
}

export default migration
