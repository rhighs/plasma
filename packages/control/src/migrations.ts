/**
 * Schema history for the control plane.
 *
 * Every migration is an id plus a single SQL string, checksummed on apply so a
 * mutated migration is caught rather than silently skipped. Migrations must be
 * forward-compatible with the previous release for one version: a rollback
 * cannot reverse them, so a release may only add tables and columns.
 */
export interface Migration {
  readonly id: string
  readonly sql: string
}

export const migrations: ReadonlyArray<Migration> = [
  {
    id: "0001_accounts_machines_pairing",
    sql: `
      CREATE TABLE account (
        id             text PRIMARY KEY,
        email          text NOT NULL,
        email_lower    text NOT NULL UNIQUE,
        password_hash  text NOT NULL,
        created_at     bigint NOT NULL,
        disabled_at    bigint
      );

      CREATE TABLE login_session (
        id                    text PRIMARY KEY,
        account_id            text NOT NULL REFERENCES account(id) ON DELETE CASCADE,
        label                 text,
        platform              text,
        refresh_hash          text NOT NULL,
        previous_refresh_hash text,
        created_at            bigint NOT NULL,
        last_used_at          bigint NOT NULL,
        expires_at            bigint NOT NULL,
        revoked_at            bigint
      );
      CREATE INDEX login_session_account_idx ON login_session (account_id);

      CREATE TABLE machine (
        id           text PRIMARY KEY,
        account_id   text NOT NULL REFERENCES account(id) ON DELETE CASCADE,
        name         text NOT NULL,
        hostname     text,
        os           text,
        arch         text,
        version      text,
        generation   integer NOT NULL DEFAULT 0,
        status       text NOT NULL DEFAULT 'offline',
        last_seen_at bigint,
        created_at   bigint NOT NULL,
        revoked_at   bigint
      );
      CREATE INDEX machine_account_idx ON machine (account_id);

      CREATE TABLE machine_key (
        id           text PRIMARY KEY,
        machine_id   text NOT NULL REFERENCES machine(id) ON DELETE CASCADE,
        algorithm    text NOT NULL,
        public_key   text NOT NULL UNIQUE,
        created_at   bigint NOT NULL,
        revoked_at   bigint,
        last_used_at bigint
      );
      CREATE INDEX machine_key_machine_idx ON machine_key (machine_id);

      CREATE TABLE pairing_request (
        id               text PRIMARY KEY,
        device_code_hash text NOT NULL UNIQUE,
        user_code        text NOT NULL UNIQUE,
        public_key       text NOT NULL,
        algorithm        text NOT NULL,
        machine_name     text NOT NULL,
        hostname         text,
        os               text,
        arch             text,
        version          text,
        created_at       bigint NOT NULL,
        expires_at       bigint NOT NULL,
        approved_by      text REFERENCES account(id) ON DELETE SET NULL,
        approved_at      bigint,
        denied_at        bigint,
        consumed_at      bigint,
        machine_id       text REFERENCES machine(id) ON DELETE SET NULL
      );
      CREATE INDEX pairing_request_expires_idx ON pairing_request (expires_at);

      CREATE TABLE machine_nonce (
        id          text PRIMARY KEY,
        machine_id  text NOT NULL REFERENCES machine(id) ON DELETE CASCADE,
        nonce       text NOT NULL,
        created_at  bigint NOT NULL,
        expires_at  bigint NOT NULL,
        consumed_at bigint
      );
      CREATE INDEX machine_nonce_machine_idx ON machine_nonce (machine_id);

      CREATE TABLE service_identity (
        id          text PRIMARY KEY,
        algorithm   text NOT NULL,
        public_key  text NOT NULL,
        private_key text NOT NULL,
        created_at  bigint NOT NULL
      );

      CREATE TABLE rate_limit (
        bucket       text NOT NULL,
        subject      text NOT NULL,
        window_start bigint NOT NULL,
        count        integer NOT NULL,
        PRIMARY KEY (bucket, subject, window_start)
      );

      CREATE TABLE audit_event (
        id         text PRIMARY KEY,
        account_id text,
        machine_id text,
        actor      text NOT NULL,
        action     text NOT NULL,
        target     text,
        result     text NOT NULL,
        created_at bigint NOT NULL
      );
      CREATE INDEX audit_event_account_idx ON audit_event (account_id, created_at);
      CREATE INDEX audit_event_machine_idx ON audit_event (machine_id, created_at);
    `,
  },
  {
    id: "0002_machine_index",
    sql: `
      ALTER TABLE machine ADD COLUMN index_revision bigint NOT NULL DEFAULT 0;

      CREATE TABLE workspace_index (
        machine_id   text NOT NULL REFERENCES machine(id) ON DELETE CASCADE,
        workspace_id text NOT NULL,
        project_id   text NOT NULL,
        kind         text NOT NULL,
        name         text NOT NULL,
        directory    text NOT NULL,
        vcs          text,
        revision     bigint NOT NULL,
        updated_at   bigint NOT NULL,
        PRIMARY KEY (machine_id, workspace_id)
      );

      CREATE TABLE session_index (
        machine_id       text NOT NULL REFERENCES machine(id) ON DELETE CASCADE,
        session_id       text NOT NULL,
        workspace_id     text,
        parent_id        text,
        title            text,
        outcome          text,
        status           text NOT NULL,
        last_activity_at bigint NOT NULL,
        revision         bigint NOT NULL,
        updated_at       bigint NOT NULL,
        PRIMARY KEY (machine_id, session_id)
      );
      CREATE INDEX session_index_machine_activity_idx ON session_index (machine_id, last_activity_at DESC);
    `,
  },
  {
    id: "0003_machine_metadata_only",
    sql: `
      ALTER TABLE machine ADD COLUMN metadata_only boolean NOT NULL DEFAULT false;
    `,
  },
  {
    id: "0004_google_identity",
    sql: `
      -- A Google account has no password. NULL is the honest representation of
      -- that: a placeholder hash would claim a password exists and would keep
      -- password login in a comparison it can never win.
      ALTER TABLE account ALTER COLUMN password_hash DROP NOT NULL;

      -- The stable Google subject (the ID token's "sub"), one per account. A
      -- plain unique index already treats NULLs as distinct, so accounts
      -- without Google sign-in are unaffected.
      ALTER TABLE account ADD COLUMN google_subject text;
      CREATE UNIQUE INDEX account_google_subject_idx ON account (google_subject);

      -- One row per started Google sign-in. The state is single-use and
      -- expires; the callback fills in the verified identity and the hashed
      -- handoff code the app redeems with its PKCE verifier.
      CREATE TABLE google_flow (
        state              text PRIMARY KEY,
        nonce              text NOT NULL,
        code_challenge     text NOT NULL,
        redirect_uri       text NOT NULL,
        device_label       text,
        device_platform    text,
        created_at         bigint NOT NULL,
        expires_at         bigint NOT NULL,
        callback_at        bigint,
        consumed_at        bigint,
        exchange_code_hash text,
        google_subject     text,
        google_email       text
      );
      CREATE INDEX google_flow_expires_idx ON google_flow (expires_at);
    `,
  },
  {
    id: "0005_run_dag",
    sql: `
      CREATE TABLE dag_run (
        id                text PRIMARY KEY,
        account_id        text NOT NULL REFERENCES account(id) ON DELETE CASCADE,
        machine_id        text NOT NULL REFERENCES machine(id) ON DELETE CASCADE,
        generation        integer NOT NULL,
        revision          bigint NOT NULL DEFAULT 0,
        status            text NOT NULL DEFAULT 'running',
        created_at        bigint NOT NULL,
        cancel_requested_at bigint,
        finished_at       bigint
      );
      CREATE INDEX dag_run_machine_idx ON dag_run (machine_id, status);

      CREATE TABLE dag_node (
        run_id  text NOT NULL REFERENCES dag_run(id) ON DELETE CASCADE,
        node_id text NOT NULL,
        deps    text[] NOT NULL DEFAULT '{}',
        state   text NOT NULL DEFAULT 'pending',
        fence   integer NOT NULL DEFAULT 0,
        updated_at bigint NOT NULL,
        PRIMARY KEY (run_id, node_id)
      );
    `,
  },
]
