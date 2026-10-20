import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20261018142220_harness",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`
        CREATE TABLE \`harness_conversation\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`provider\` text NOT NULL,
          \`time_identified\` integer NOT NULL,
          CONSTRAINT \`fk_harness_conversation_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_interaction\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`run_id\` text NOT NULL,
          \`kind\` text NOT NULL,
          \`prompt\` text NOT NULL,
          \`status\` text NOT NULL,
          \`outcome\` text,
          \`time_requested\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`fk_harness_interaction_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE,
          CONSTRAINT \`fk_harness_interaction_run_id_harness_run_id_fk\` FOREIGN KEY (\`run_id\`) REFERENCES \`harness_run\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_launch\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`provider\` text NOT NULL,
          \`status\` text NOT NULL,
          \`reason\` text,
          \`exit_code\` integer,
          \`time_admitted\` integer NOT NULL,
          \`time_ended\` integer,
          CONSTRAINT \`fk_harness_launch_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_log\` (
          \`session_id\` text NOT NULL,
          \`seq\` integer NOT NULL,
          \`event_id\` text NOT NULL,
          \`type\` text NOT NULL,
          \`data\` text NOT NULL,
          \`time_created\` integer NOT NULL,
          CONSTRAINT \`harness_log_pk\` PRIMARY KEY(\`session_id\`, \`seq\`),
          CONSTRAINT \`fk_harness_log_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_run\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`launch_id\` text NOT NULL,
          \`text\` text NOT NULL,
          \`dispatch\` text NOT NULL,
          \`status\` text,
          \`reason\` text,
          \`time_admitted\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`fk_harness_run_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE,
          CONSTRAINT \`fk_harness_run_launch_id_harness_launch_id_fk\` FOREIGN KEY (\`launch_id\`) REFERENCES \`harness_launch\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_session\` (
          \`session_id\` text PRIMARY KEY,
          \`provider\` text NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`fk_harness_session_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_snapshot\` (
          \`session_id\` text PRIMARY KEY,
          \`watermark\` integer NOT NULL,
          \`lifecycle\` text NOT NULL,
          \`freshness\` text NOT NULL,
          \`conversation_id\` text,
          \`launch_id\` text,
          \`run_id\` text,
          \`recovery_reason\` text,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`fk_harness_snapshot_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_transcript\` (
          \`session_id\` text NOT NULL,
          \`run_id\` text NOT NULL,
          \`ordinal\` integer NOT NULL,
          \`kind\` text NOT NULL,
          \`text\` text NOT NULL,
          \`seq\` integer NOT NULL,
          \`time_created\` integer NOT NULL,
          CONSTRAINT \`harness_transcript_pk\` PRIMARY KEY(\`run_id\`, \`ordinal\`),
          CONSTRAINT \`fk_harness_transcript_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE,
          CONSTRAINT \`fk_harness_transcript_run_id_harness_run_id_fk\` FOREIGN KEY (\`run_id\`) REFERENCES \`harness_run\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`harness_work\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`run_id\` text NOT NULL,
          \`parent_id\` text,
          \`title\` text NOT NULL,
          \`status\` text NOT NULL,
          \`time_observed\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`fk_harness_work_session_id_harness_session_session_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`harness_session\`(\`session_id\`) ON DELETE CASCADE,
          CONSTRAINT \`fk_harness_work_run_id_harness_run_id_fk\` FOREIGN KEY (\`run_id\`) REFERENCES \`harness_run\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`ALTER TABLE \`session_v2\` ADD \`execution_kind\` text DEFAULT 'native' NOT NULL;`)
      yield* tx.run(`CREATE INDEX \`harness_conversation_session_idx\` ON \`harness_conversation\` (\`session_id\`);`)
      yield* tx.run(
        `CREATE INDEX \`harness_interaction_session_status_idx\` ON \`harness_interaction\` (\`session_id\`,\`status\`);`,
      )
      yield* tx.run(`CREATE INDEX \`harness_launch_session_idx\` ON \`harness_launch\` (\`session_id\`);`)
      yield* tx.run(`CREATE UNIQUE INDEX \`harness_log_event_idx\` ON \`harness_log\` (\`event_id\`);`)
      yield* tx.run(
        `CREATE INDEX \`harness_log_session_type_seq_idx\` ON \`harness_log\` (\`session_id\`,\`type\`,\`seq\`);`,
      )
      yield* tx.run(`CREATE INDEX \`harness_run_session_idx\` ON \`harness_run\` (\`session_id\`);`)
      yield* tx.run(
        `CREATE INDEX \`harness_transcript_session_seq_idx\` ON \`harness_transcript\` (\`session_id\`,\`seq\`);`,
      )
      yield* tx.run(`CREATE INDEX \`harness_work_session_run_idx\` ON \`harness_work\` (\`session_id\`,\`run_id\`);`)
    })
  },
}

export default migration
