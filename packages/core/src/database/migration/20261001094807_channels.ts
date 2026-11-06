import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261001094807_channels",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`
        CREATE TABLE \`channel_member\` (
          \`channel_id\` text NOT NULL,
          \`session_id\` text NOT NULL,
          \`cursor\` integer DEFAULT 0 NOT NULL,
          \`notify\` text DEFAULT 'mentions' NOT NULL,
          \`time_joined\` integer NOT NULL,
          \`time_left\` integer,
          CONSTRAINT \`channel_member_pk\` PRIMARY KEY(\`channel_id\`, \`session_id\`),
          CONSTRAINT \`fk_channel_member_channel_id_channel_id_fk\` FOREIGN KEY (\`channel_id\`) REFERENCES \`channel\`(\`id\`) ON DELETE CASCADE,
          CONSTRAINT \`fk_channel_member_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`channel_post\` (
          \`id\` text PRIMARY KEY,
          \`channel_id\` text NOT NULL,
          \`seq\` integer NOT NULL,
          \`sender\` text NOT NULL,
          \`text\` text NOT NULL,
          \`reply_to\` text,
          \`mentions\` text NOT NULL,
          \`task_id\` text,
          \`time_created\` integer NOT NULL,
          CONSTRAINT \`fk_channel_post_channel_id_channel_id_fk\` FOREIGN KEY (\`channel_id\`) REFERENCES \`channel\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`channel\` (
          \`id\` text PRIMARY KEY,
          \`root_session_id\` text NOT NULL,
          \`name\` text NOT NULL,
          \`topic\` text,
          \`rule\` text NOT NULL,
          \`rule_ref\` text,
          \`created_by\` text NOT NULL,
          \`seq\` integer DEFAULT 0 NOT NULL,
          \`user_cursor\` integer DEFAULT 0 NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_archived\` integer,
          CONSTRAINT \`fk_channel_root_session_id_session_v2_id_fk\` FOREIGN KEY (\`root_session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`CREATE INDEX \`channel_member_session_idx\` ON \`channel_member\` (\`session_id\`);`)
      yield* tx.run(`CREATE UNIQUE INDEX \`channel_post_seq_idx\` ON \`channel_post\` (\`channel_id\`,\`seq\`);`)
      yield* tx.run(`CREATE UNIQUE INDEX \`channel_root_name_idx\` ON \`channel\` (\`root_session_id\`,\`name\`);`)
    })
  },
}

export default migration
