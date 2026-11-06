import { Effect } from "effect"
import type { DatabaseMigration } from "./migration.js"

const schema: Omit<DatabaseMigration.Migration, "id"> = {
  up(tx) {
    return Effect.gen(function* () {
      yield* tx.run(`
        CREATE TABLE \`account_state\` (
          \`id\` integer PRIMARY KEY,
          \`active_account_id\` text,
          \`active_org_id\` text,
          CONSTRAINT \`fk_account_state_active_account_id_account_id_fk\` FOREIGN KEY (\`active_account_id\`) REFERENCES \`account\`(\`id\`) ON DELETE SET NULL
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`account\` (
          \`id\` text PRIMARY KEY,
          \`email\` text NOT NULL,
          \`url\` text NOT NULL,
          \`access_token\` text NOT NULL,
          \`refresh_token\` text NOT NULL,
          \`token_expiry\` integer,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`control_account\` (
          \`email\` text NOT NULL,
          \`url\` text NOT NULL,
          \`access_token\` text NOT NULL,
          \`refresh_token\` text NOT NULL,
          \`token_expiry\` integer,
          \`active\` integer NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`control_account_pk\` PRIMARY KEY(\`email\`, \`url\`)
        );
      `)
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
      yield* tx.run(`
        CREATE TABLE \`credential\` (
          \`id\` text PRIMARY KEY,
          \`integration_id\` text,
          \`label\` text NOT NULL,
          \`value\` text NOT NULL,
          \`connector_id\` text,
          \`method_id\` text,
          \`active\` integer,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`event_sequence\` (
          \`aggregate_id\` text PRIMARY KEY,
          \`seq\` integer NOT NULL,
          \`owner_id\` text
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`event\` (
          \`id\` text PRIMARY KEY,
          \`aggregate_id\` text NOT NULL,
          \`seq\` integer NOT NULL,
          \`created\` integer DEFAULT 0 NOT NULL,
          \`type\` text NOT NULL,
          \`data\` text NOT NULL,
          CONSTRAINT \`fk_event_aggregate_id_event_sequence_aggregate_id_fk\` FOREIGN KEY (\`aggregate_id\`) REFERENCES \`event_sequence\`(\`aggregate_id\`) ON DELETE CASCADE
        );
      `)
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
          \`response_fingerprint\` text,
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
      yield* tx.run(`
        CREATE TABLE \`kv\` (
          \`key\` text PRIMARY KEY,
          \`value\` text NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL
        );
      `)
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
        CREATE TABLE \`permission\` (
          \`id\` text PRIMARY KEY,
          \`project_id\` text NOT NULL,
          \`action\` text NOT NULL,
          \`resource\` text NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`fk_permission_project_id_project_id_fk\` FOREIGN KEY (\`project_id\`) REFERENCES \`project\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`project_directory\` (
          \`project_id\` text NOT NULL,
          \`directory\` text NOT NULL,
          \`type\` text,
          \`strategy\` text,
          \`time_created\` integer NOT NULL,
          CONSTRAINT \`project_directory_pk\` PRIMARY KEY(\`project_id\`, \`directory\`),
          CONSTRAINT \`fk_project_directory_project_id_project_id_fk\` FOREIGN KEY (\`project_id\`) REFERENCES \`project\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`project\` (
          \`id\` text PRIMARY KEY,
          \`worktree\` text NOT NULL,
          \`vcs\` text,
          \`name\` text,
          \`icon_url\` text,
          \`icon_url_override\` text,
          \`icon_color\` text,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          \`time_initialized\` integer,
          \`time_active\` integer DEFAULT 0 NOT NULL,
          \`sandboxes\` text NOT NULL,
          \`commands\` text
        );
      `)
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
      yield* tx.run(`
        CREATE TABLE \`instruction_blob\` (
          \`hash\` text PRIMARY KEY,
          \`value\` text
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`instruction_entry\` (
          \`session_id\` text NOT NULL,
          \`key\` text NOT NULL,
          \`value\` text,
          \`removed\` integer DEFAULT false NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          CONSTRAINT \`instruction_entry_pk\` PRIMARY KEY(\`session_id\`, \`key\`),
          CONSTRAINT \`fk_instruction_entry_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`instruction_state\` (
          \`session_id\` text PRIMARY KEY,
          \`epoch_start\` integer NOT NULL,
          \`through_seq\` integer NOT NULL,
          \`initial_values\` text NOT NULL,
          \`current_values\` text NOT NULL,
          CONSTRAINT \`fk_instruction_state_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`session_inbox\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`type\` text NOT NULL,
          \`payload\` text NOT NULL,
          \`delivery\` text NOT NULL,
          \`enqueued_seq\` integer NOT NULL,
          \`time_created\` integer NOT NULL,
          CONSTRAINT \`fk_session_inbox_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`session_message\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`type\` text NOT NULL,
          \`seq\` integer NOT NULL,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          \`data\` text NOT NULL,
          CONSTRAINT \`fk_session_message_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`session_pending\` (
          \`id\` text PRIMARY KEY,
          \`session_id\` text NOT NULL,
          \`type\` text NOT NULL,
          \`data\` text NOT NULL,
          \`delivery\` text,
          \`admitted_seq\` integer NOT NULL,
          \`time_created\` integer NOT NULL,
          CONSTRAINT \`fk_session_pending_session_id_session_v2_id_fk\` FOREIGN KEY (\`session_id\`) REFERENCES \`session_v2\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`session_v2\` (
          \`id\` text PRIMARY KEY,
          \`execution_kind\` text DEFAULT 'native' NOT NULL,
          \`project_id\` text NOT NULL,
          \`workspace_id\` text,
          \`parent_id\` text,
          \`fork_session_id\` text,
          \`fork_boundary\` text,
          \`slug\` text NOT NULL,
          \`directory\` text NOT NULL,
          \`path\` text,
          \`title\` text,
          \`version\` text NOT NULL,
          \`share_url\` text,
          \`summary_additions\` integer,
          \`summary_deletions\` integer,
          \`summary_files\` integer,
          \`summary_diffs\` text,
          \`metadata\` text,
          \`resume_requester_id\` text,
          \`resume_task_id\` text,
          \`cost\` real DEFAULT 0 NOT NULL,
          \`tokens_input\` integer DEFAULT 0 NOT NULL,
          \`tokens_output\` integer DEFAULT 0 NOT NULL,
          \`tokens_reasoning\` integer DEFAULT 0 NOT NULL,
          \`tokens_cache_read\` integer DEFAULT 0 NOT NULL,
          \`tokens_cache_write\` integer DEFAULT 0 NOT NULL,
          \`revert\` text,
          \`permission\` text,
          \`agent\` text,
          \`model\` text,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          \`time_idle\` integer,
          \`time_viewed\` integer,
          \`idle_outcome\` text,
          \`time_compacting\` integer,
          \`time_archived\` integer,
          \`time_suspended\` integer,
          \`resume_attempts\` integer DEFAULT 0 NOT NULL,
          CONSTRAINT \`fk_session_v2_project_id_project_id_fk\` FOREIGN KEY (\`project_id\`) REFERENCES \`project\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`skill_usage\` (
          \`skill_id\` text PRIMARY KEY,
          \`loads\` integer DEFAULT 0 NOT NULL,
          \`last_used_at\` integer NOT NULL,
          \`last_session_id\` text NOT NULL,
          \`last_caller\` text NOT NULL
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
          \`description\` text,
          \`args\` text,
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
          \`ordinal\` integer,
          \`phase\` text,
          \`agent\` text,
          \`model\` text,
          \`isolation\` text,
          \`tool_calls\` integer,
          \`last_progress_at\` integer,
          \`cached\` integer,
          \`attempt_reason\` text,
          \`skipped\` integer,
          \`time_created\` integer NOT NULL,
          \`time_updated\` integer NOT NULL,
          \`time_started\` integer,
          \`time_completed\` integer,
          CONSTRAINT \`workflow_step_pk\` PRIMARY KEY(\`run_id\`, \`id\`),
          CONSTRAINT \`fk_workflow_step_run_id_workflow_run_id_fk\` FOREIGN KEY (\`run_id\`) REFERENCES \`workflow_run\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`workspace\` (
          \`id\` text PRIMARY KEY,
          \`provider\` text NOT NULL,
          \`binding\` text,
          \`created_at\` integer NOT NULL,
          \`last_used_at\` integer NOT NULL
        );
      `)
      yield* tx.run(`
        CREATE TABLE \`worktree\` (
          \`project_id\` text NOT NULL,
          \`directory\` text NOT NULL,
          \`strategy\` text,
          \`time_created\` integer NOT NULL,
          CONSTRAINT \`worktree_pk\` PRIMARY KEY(\`project_id\`, \`directory\`),
          CONSTRAINT \`fk_worktree_project_id_project_id_fk\` FOREIGN KEY (\`project_id\`) REFERENCES \`project\`(\`id\`) ON DELETE CASCADE
        );
      `)
      yield* tx.run(`CREATE INDEX \`channel_member_session_idx\` ON \`channel_member\` (\`session_id\`);`)
      yield* tx.run(`CREATE UNIQUE INDEX \`channel_post_seq_idx\` ON \`channel_post\` (\`channel_id\`,\`seq\`);`)
      yield* tx.run(`CREATE UNIQUE INDEX \`channel_root_name_idx\` ON \`channel\` (\`root_session_id\`,\`name\`);`)
      yield* tx.run(`CREATE UNIQUE INDEX \`event_aggregate_seq_idx\` ON \`event\` (\`aggregate_id\`,\`seq\`);`)
      yield* tx.run(`CREATE INDEX \`event_aggregate_type_seq_idx\` ON \`event\` (\`aggregate_id\`,\`type\`,\`seq\`);`)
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
      yield* tx.run(`CREATE INDEX \`mailbox_recipient_idx\` ON \`mailbox\` (\`recipient\`,\`time_read\`);`)
      yield* tx.run(`CREATE INDEX \`mailbox_inbox_idx\` ON \`mailbox\` (\`inbox_id\`);`)
      yield* tx.run(
        `CREATE UNIQUE INDEX \`permission_project_action_resource_idx\` ON \`permission\` (\`project_id\`,\`action\`,\`resource\`);`,
      )
      yield* tx.run(
        `CREATE INDEX \`session_inbox_session_delivery_seq_idx\` ON \`session_inbox\` (\`session_id\`,\`delivery\`,\`enqueued_seq\`);`,
      )
      yield* tx.run(
        `CREATE UNIQUE INDEX \`session_inbox_session_enqueued_seq_idx\` ON \`session_inbox\` (\`session_id\`,\`enqueued_seq\`);`,
      )
      yield* tx.run(
        `CREATE UNIQUE INDEX \`session_message_session_seq_idx\` ON \`session_message\` (\`session_id\`,\`seq\`);`,
      )
      yield* tx.run(
        `CREATE INDEX \`session_message_session_type_seq_idx\` ON \`session_message\` (\`session_id\`,\`type\`,\`seq\`);`,
      )
      yield* tx.run(
        `CREATE INDEX \`session_message_session_time_created_id_idx\` ON \`session_message\` (\`session_id\`,\`time_created\`,\`id\`);`,
      )
      yield* tx.run(`CREATE INDEX \`session_message_time_created_idx\` ON \`session_message\` (\`time_created\`);`)
      yield* tx.run(
        `CREATE INDEX \`session_pending_session_delivery_seq_idx\` ON \`session_pending\` (\`session_id\`,\`delivery\`,\`admitted_seq\`);`,
      )
      yield* tx.run(
        `CREATE UNIQUE INDEX \`session_pending_session_compaction_idx\` ON \`session_pending\` (\`session_id\`) WHERE "session_pending"."type" = 'compaction';`,
      )
      yield* tx.run(
        `CREATE UNIQUE INDEX \`session_pending_session_admitted_seq_idx\` ON \`session_pending\` (\`session_id\`,\`admitted_seq\`);`,
      )
      yield* tx.run(`CREATE INDEX \`session_v2_project_idx\` ON \`session_v2\` (\`project_id\`);`)
      yield* tx.run(`CREATE INDEX \`session_v2_workspace_idx\` ON \`session_v2\` (\`workspace_id\`);`)
      yield* tx.run(`CREATE INDEX \`session_v2_parent_idx\` ON \`session_v2\` (\`parent_id\`);`)
      yield* tx.run(
        `CREATE INDEX \`session_v2_time_suspended_idx\` ON \`session_v2\` (\`time_suspended\`) WHERE "session_v2"."time_suspended" is not null;`,
      )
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

export default schema
