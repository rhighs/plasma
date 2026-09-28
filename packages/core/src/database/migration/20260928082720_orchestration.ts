import { Effect } from "effect"
import type { DatabaseMigration } from "../migration.js"

const migration: DatabaseMigration.Migration = {
  id: "20260928082720_orchestration",
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`
        CREATE TABLE \`mailbox\` (
          \`id\` text PRIMARY KEY,
          \`sender\` text NOT NULL,
          \`recipient\` text NOT NULL,
          \`kind\` text NOT NULL,
          \`text\` text NOT NULL,
          \`payload\` text,
          \`reply_to\` text,
          \`task_id\` text,
          \`inbox_id\` text,
          \`time_created\` integer NOT NULL,
          \`time_read\` integer,
          CONSTRAINT \`fk_mailbox_recipient_session_v2_id_fk\` FOREIGN KEY (\`recipient\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`task\` (
          \`id\` text PRIMARY KEY,
          \`parent_id\` text NOT NULL,
          \`session_id\` text,
          \`owner\` text,
          \`title\` text NOT NULL,
          \`description\` text,
          \`status\` text NOT NULL,
          \`dependencies\` text NOT NULL,
          \`agent\` text,
          \`model\` text,
          \`background\` integer DEFAULT false NOT NULL,
          \`isolation\` text,
          \`worktree\` text,
          \`workflow_run_id\` text,
          \`workflow_step_id\` text,
          \`team_id\` text,
          \`result\` text,
          \`error\` text,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          \`time_started\` integer,
          \`time_completed\` integer,
          CONSTRAINT \`fk_task_parent_id_session_v2_id_fk\` FOREIGN KEY (\`parent_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`team\` (
          \`id\` text PRIMARY KEY,
          \`name\` text NOT NULL,
          \`lead_session_id\` text NOT NULL,
          \`members\` text NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`fk_team_lead_session_id_session_v2_id_fk\` FOREIGN KEY (\`lead_session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`workflow_run\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`workflow\` text NOT NULL,
          \`source\` text NOT NULL,
          \`path\` text,
          \`input\` text,
          \`status\` text NOT NULL,
          \`current_step\` text,
          \`reason\` text,
          \`result\` text,
          \`error\` text,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          \`time_completed\` integer,
          CONSTRAINT \`fk_workflow_run_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`workflow_step\` (
          \`run_id\` text NOT NULL,
          \`id\` text NOT NULL,
          \`parent_id\` text,
          \`kind\` text NOT NULL,
          \`title\` text NOT NULL,
          \`state\` text NOT NULL,
          \`attempt\` integer NOT NULL,
          \`fingerprint\` text NOT NULL,
          \`input\` text,
          \`result\` text,
          \`error\` text,
          \`task_id\` text,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          \`time_started\` integer,
          \`time_completed\` integer,
          CONSTRAINT \`workflow_step_pk\` PRIMARY KEY(\`run_id\`, \`id\`),
          CONSTRAINT \`fk_workflow_step_run_id_workflow_run_id_fk\` FOREIGN KEY (\`run_id\`) REFERENCES \`workflow_run\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`CREATE INDEX \`mailbox_recipient_idx\` ON \`mailbox\` (\`recipient\`,\`time_read\`);`)
      yield* tx.run(`CREATE INDEX \`mailbox_inbox_idx\` ON \`mailbox\` (\`inbox_id\`);`)
      yield* tx.run(`CREATE INDEX \`task_parent_idx\` ON \`task\` (\`parent_id\`);`)
      yield* tx.run(`CREATE INDEX \`task_session_idx\` ON \`task\` (\`session_id\`);`)
      yield* tx.run(`CREATE INDEX \`task_workflow_idx\` ON \`task\` (\`workflow_run_id\`);`)
      yield* tx.run(`CREATE INDEX \`task_team_idx\` ON \`task\` (\`team_id\`);`)
      yield* tx.run(`CREATE INDEX \`team_lead_idx\` ON \`team\` (\`lead_session_id\`);`)
      yield* tx.run(`CREATE INDEX \`workflow_run_session_idx\` ON \`workflow_run\` (\`session_id\`);`)
      yield* tx.run(`CREATE INDEX \`workflow_run_status_idx\` ON \`workflow_run\` (\`status\`);`)
    })
  },
}

export default migration
