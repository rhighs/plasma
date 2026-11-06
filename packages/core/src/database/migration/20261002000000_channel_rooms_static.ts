import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

/**
 * Rooms moved out of core into the rooms plugin. A legacy room row becomes a plain static
 * channel tagged with the plugin-owned marker `rule_ref = 'supercode.rooms'`, which the plugin
 * uses to recognize the rooms it manages. Core never interprets the marker.
 */
const migration: DatabaseMigration.Migration = {
  id: "20261002000000_channel_rooms_static",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(
        `UPDATE \`channel\` SET \`rule\` = 'static', \`rule_ref\` = 'supercode.rooms' WHERE \`rule\` = 'room'`,
      )
    })
  },
}

export default migration
