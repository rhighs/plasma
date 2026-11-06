import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261026171824_workflow_parity",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`ALTER TABLE \`workflow_run\` ADD \`description\` text;`)
      yield* tx.run(`ALTER TABLE \`workflow_run\` ADD \`args\` text;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`ordinal\` integer;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`phase\` text;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`agent\` text;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`model\` text;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`isolation\` text;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`tool_calls\` integer;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`last_progress_at\` integer;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`cached\` integer;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`attempt_reason\` text;`)
      yield* tx.run(`ALTER TABLE \`workflow_step\` ADD \`skipped\` integer;`)
    })
  },
}

export default migration
