import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261019121521_repo_set",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`
        CREATE TABLE \`repo_set\` (
          \`id\` text PRIMARY KEY,
          \`name\` text NOT NULL,
          \`members\` text NOT NULL,
          \`time_created\` integer NOT NULL
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`repo_task\` (
          \`id\` text PRIMARY KEY,
          \`set_id\` text NOT NULL,
          \`name\` text NOT NULL,
          \`members\` text NOT NULL,
          \`time_created\` integer NOT NULL
        );
      `)
    })
  },
}

export default migration
