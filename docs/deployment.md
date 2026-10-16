# Deployment

The remote control plane runs as a single-host Coolify deployment: one Compose
application from this repository, one Postgres service on the same host, HTTPS
through Coolify's proxy. Machines are not containerized — users run the
connector the way they install Supercode (`install.sh`); the web app is not
built yet (U7–U9), and the Compose file carries a marked placeholder for it.

| Piece | Where it lives |
| --- | --- |
| Compose definition | `deploy/coolify/docker-compose.yaml` |
| Control-plane image | `deploy/coolify/Dockerfile.control` |
| Environment reference | `deploy/coolify/.env.example` (documentation only) |
| Migration entry | `packages/control/script/migrate.ts` |
| Health endpoints | `GET /healthz` (liveness), `GET /readyz` (readiness) |

Anything marked **[verify]** is not guaranteed by Coolify's documentation. It is
checked on the running instance before the first deploy and the answer is
recorded in the verification record at the end of this document.

## Coolify configuration

Create the resource as a **Docker Compose application** from the Git repository:

- **Build strategy**: Compose (not Raw).
- **Base Directory**: `/`
- **Docker Compose Location**: `/deploy/coolify/docker-compose.yaml`

Coolify parses the file, injects the container names, labels, volumes, networks
and proxy configuration, and creates an editable variable for every `${VAR}` it
finds. Do not hand-write proxy labels; that is only required in Raw mode, which
this deployment does not use.

`exclude_from_hc` on the `migrate` service is Coolify's own field, not a Compose
one: Coolify strips it before the file reaches `docker compose`. A plain
`docker compose config` therefore reports exactly that key as not allowed, which
is expected and not a reason to remove it — without it, the one-shot migration
container would decide application health.

The stack can be exercised locally before the first deploy, with a throwaway
database, by passing the same variables the file expects
(`PUBLIC_BASE_URL=https://local.test SERVICE_USER_POSTGRES=… SERVICE_PASSWORD_64_POSTGRES=… SERVICE_REALBASE64_64_CONTROL=… SERVICE_FQDN_CONTROL=local.test docker compose -f deploy/coolify/docker-compose.yaml …`)
and removing the `exclude_from_hc` line for the duration, since only Coolify
understands it.

Then:

1. Open **Environment Variables** and set the required values from the table
   below. Coolify generates `SERVICE_*` values itself; those appear there once
   the Compose file is loaded and are never typed by a person.
2. Open **Domains**, select **Add domain**, choose the `control` service, and
   enter protocol `https`, the hostname, and internal port `3000`. The port is
   the container's port, not a published host port: the public request is served
   on 443 and forwarded to 3000. The repository does not publish any port with
   `ports:`, and it should not.
3. Optionally mark the staging domain **Noindex** (staging only; production must
   stay indexable).

### Validating the definition outside Coolify

`docker compose config` is the fastest structural check, and it will reject this file:

    services.migrate additional properties 'exclude_from_hc' not allowed

That key is a Coolify extension, not Compose. It keeps a one-shot migration container from
deciding the application's health — the container exits by design, so it never reports healthy,
and without the marker every deploy would be judged unhealthy. Coolify parses it; plain Compose
does not, so validate the rest of the file with that one key removed:

    sed '/exclude_from_hc/d' deploy/coolify/docker-compose.yaml > /tmp/compose.yaml
    PUBLIC_BASE_URL=https://remote.example.com \
    SERVICE_USER_POSTGRES=… SERVICE_PASSWORD_64_POSTGRES=… \
    SERVICE_REALBASE64_64_CONTROL=… SERVICE_FQDN_CONTROL=… \
    docker compose -f /tmp/compose.yaml config

The Coolify-generated values are supplied because `${VAR:?}` is deliberate: it stops a deploy
that would otherwise come up with a blank database password.

### Environment variables

The service reads exactly these names (`packages/control/src/config.ts`); the
same list with explanations is in `deploy/coolify/.env.example`.

| Variable | Required | Default | Set by |
| --- | --- | --- | --- |
| `DATABASE_URL` | yes | — | Compose, from `SERVICE_USER_POSTGRES` / `SERVICE_PASSWORD_64_POSTGRES` |
| `PUBLIC_BASE_URL` | yes | — | You, in the Environment Variables UI (`${PUBLIC_BASE_URL:?}` blocks deployment until it is set) |
| `SESSION_SECRET` | yes | — | Compose, from `SERVICE_REALBASE64_64_CONTROL`; at least 32 characters or the service refuses to start |
| `HOSTNAME` | no | `127.0.0.1` | Compose sets `0.0.0.0` so the proxy can reach the container |
| `PORT` | no | `3000` | Compose sets `3000`; must match the domain's internal port |
| `PAIRING_TTL_SECONDS` | no | `600` | Compose default, editable in the UI |
| `ACCESS_TOKEN_TTL_SECONDS` | no | `900` | Compose default, editable in the UI |
| `REFRESH_TOKEN_TTL_DAYS` | no | `30` | Compose default, editable in the UI |
| `AUTH_GOOGLE_ID` | no | — | You, in the Environment Variables UI; Google sign-in is off unless both credentials are set, and setting only one is a boot error |
| `AUTH_GOOGLE_SECRET` | no | — | You; never given to the app |
| `GOOGLE_ALLOWED_DOMAINS` | no | empty (denies everyone) | You, in the Environment Variables UI |
| `GOOGLE_APP_REDIRECT_URI` | no | `supercode://remote/google` | Compose default, editable in the UI |
| `GOOGLE_FLOW_TTL_SECONDS` | no | `600` | Compose default, editable in the UI |
| `SOURCE_COMMIT` / `SUPERCODE_VERSION` | no | `unknown` | Coolify substitutes the deployed commit into `SUPERCODE_VERSION` so `/healthz` reports the running revision **[verify]** |

Secrets are runtime-only: nothing is compiled into the image, and the web build
receives only `PUBLIC_BASE_URL`. Rotating `SESSION_SECRET` signs every client
out; it does not touch local sessions on machines.

`LOG_LEVEL`, `METRICS_ENABLED`, `PUSH_PROVIDER` and `EXPO_ACCESS_TOKEN` appear in
the plan's environment list but nothing in the current code reads them. Do not
set them yet; they are reserved for the push-notification and observability
work, and setting them now would only look like it had an effect.

### Google sign-in

Human sign-in can use a Google account instead of a password. It is configured
with a Google OAuth client of type **Web application** (Google Cloud console →
APIs & Services → Credentials):

1. Set `AUTH_GOOGLE_ID` and `AUTH_GOOGLE_SECRET` — both, or the service refuses
   to start. The secret stays in this container's environment and is never
   given to the app.
2. Register exactly one authorized redirect URI:
   `https://<PUBLIC_BASE_URL host>/api/remote/account/google/callback`. It is
   built from `PUBLIC_BASE_URL`, so a domain change means updating both the
   environment and the Google console entry.
3. Set `GOOGLE_ALLOWED_DOMAINS` to the domains that may sign in. Sign-in can
   create accounts, so an empty value denies every Google account rather than
   granting access to the internet.

The app never talks to Google and never holds the client secret. It generates a
PKCE verifier, asks `POST /api/remote/account/google/start` for an authorization
URL, opens it in the **system browser** (RFC 8252: not an embedded webview),
waits for the control plane to send the browser back to its custom scheme
(`GOOGLE_APP_REDIRECT_URI`) with a single-use `code` or `?error=`, then redeems
the code with `POST /api/remote/account/google/exchange` and the PKCE verifier.
The result is the same token pair password sign-in returns: a short-lived
access token, a rotating refresh token, and one revocable device row.

The control plane verifies Google's ID token — signature against Google's
published keys, issuer, audience, expiry and the flow's nonce — and requires a
verified email. It links the identity to the account with the same email when
one exists (so an account created before Google sign-in keeps its machines and
sessions; the password keeps working), and an unverified Google email is
refused outright: it can never link to, or take over, a password account. The
state and the handoff code are each single-use, and both expire with
`GOOGLE_FLOW_TTL_SECONDS`. **[verify]** — the full browser round trip has not
been run against a real deployment yet; run it on a device before enabling
Google sign-in for users, and record it in the checklist below.

## Domains, HTTPS and long-lived connections

The connection shape is what makes the proxy configuration matter. Every client
and every machine holds a WebSocket (`/api/remote/client/connect`,
`/api/remote/machine/connect`), the server sends a ping every 15 seconds
(`packages/control/src/client-socket.ts`), and machine events stream over the
same sockets. A quiet-but-healthy connection is therefore normal.

The failure mode to configure against is **Traefik's default read timeout of 60
seconds**, which Coolify's own troubleshooting documentation names as a cause of
gateway timeouts. A connection that stays quiet for a minute is closed by the
proxy, and it looks like "connections drop after a minute of idle" rather than
like a timeout error. Two things are done about it:

1. The application heartbeat (15 s) is well inside any plausible timeout. It is
   already part of the service; it is not a deployment setting.
2. The proxy's responding timeouts are raised on the Coolify server. This is a
   **server-level** change, not an application one: open **Servers → your server
   → Proxy → Configuration** and add the responding-timeout options to the
   Traefik container's command, then save and restart the proxy. The defaults to
   beat are `readTimeout` 60 s, `writeTimeout` 0 (no timeout) and `idleTimeout`
   180 s:

   ```yaml
   # shape: entrypoint name and option spelling per the proxy config on the host
   command:
     - --entryPoints.https.transport.respondingTimeouts.readTimeout=0
     - --entryPoints.https.transport.respondingTimeouts.writeTimeout=0
     - --entryPoints.https.transport.respondingTimeouts.idleTimeout=1800
   ```

   Zero means no timeout. The exact entrypoint names live in the proxy's own
   Compose file (`/data/coolify/proxy/docker-compose.yml` on the host); confirm
   them rather than copying the block blindly, and record the values used next
   to the verification record at the end of this document. **[verify]** — hold
   one machine socket and one client socket open across a quiet period longer
   than the default 60 s and confirm no close and no reconnect.

Other routing facts that are easy to get wrong:

- Path prefixes are stripped by the proxy. The plan avoids the question
  entirely by giving `control` its own subdomain. If it is ever mounted under a
  path instead, enable **Keep paths as-is** or make the app path-prefix aware.
- The app does not terminate TLS. Absolute URLs are built from
  `PUBLIC_BASE_URL`, which must be the public `https://` origin; forwarded
  proto/host handling through the proxy is confirmed end to end. **[verify]** —
  log in over the public domain and confirm socket tickets and pairing URLs come
  back with `https://` and the public hostname.
- No sticky sessions are configured or needed while there is exactly one
  control-plane replica. A second replica would need a shared fan-out channel
  (Redis) and sticky routing for sockets; that is deliberately out of scope.
- Browser CORS only accepts `PUBLIC_BASE_URL` (plus localhost dev origins), so a
  domain change must be accompanied by a `PUBLIC_BASE_URL` change.

## Migrations

Migrations run in the one-shot `migrate` service, which Coolify builds from the
same image as `control` and which runs `bun migrate.mjs`. It:

- starts only after Postgres reports healthy (`depends_on` with
  `condition: service_healthy`, which waits for readiness rather than just
  ordering the start);
- is marked `exclude_from_hc: true`, so a one-shot container never determines
  application health;
- applies migrations under a transaction-scoped Postgres advisory lock, so two
  containers starting at the same moment serialize instead of racing (covered
  by `packages/control/test/migration-lock.test.ts`);
- exits non-zero on failure, and `control` then does not start
  (`condition: service_completed_successfully`), so a broken migration fails the
  deployment loudly rather than producing a half-migrated service behind the
  proxy.

Coolify's pre-deployment and post-deployment commands are deliberately not used:
the pre-deployment command runs in the *old* container, which cannot know what
schema the incoming image expects, and it is skipped on the first deployment;
the post-deployment command runs after the deployment is already marked
complete, and its failure does not fail the deployment.

The rollback guard runs on every boot, not only during a deployment. When the
database records a migration the image does not ship, both the migrate service
and the control plane refuse to start with the offending ids named:

```
Remote control plane migration failed: The database records migrations this image does not ship (0004_…); it was migrated by a newer release. Deploy that release or newer, or restore a backup taken before it.
```

This is what makes a rollback safe, and it is why migrations must stay
forward-compatible with the previous release for one version: a rollback cannot
reverse them.

`/readyz` reports readiness against the same rule — database reachable and the
recorded schema exactly this image's. A database that has not been migrated is
reported as `connected` with a `pending` schema, not as unreachable.

### Migration checklist

- Deploy and confirm the `migrate` service exits 0 in the deployment log before
  `control` starts.
- Confirm `/readyz` reports `{"status":"ready","database":"connected","migrations":"current"}`.
- To see that a failure behaves correctly, run a deployment whose migration is
  broken in a staging environment: `control` must not start, and the domain must
  not serve the new build.

## Health, resources and logs

- **`/healthz`** answers without touching the database and reports the running
  revision. It is the liveness probe.
- **`/readyz`** reports `status`, `database`, `migrations` and `schema_version`.
  It always answers HTTP 200 with a body, so the Compose healthcheck reads the
  body (`status === "ready"`), not the status code. That check is declared in
  the Compose file — Compose applications do not use Coolify's Healthcheck page —
  and Traefik's Docker provider does not route to unhealthy containers
  (`allowEmptyServices` defaults to false).
- **Resources** are set in the Compose file (`cpus`, `mem_limit`): `control` 1
  vCPU / 1 GB, `postgres` 1 vCPU / 1 GB. The dashboard Resource Limits page is
  documented for applications and databases, and there is a community report
  that it does not apply to Compose resources, so the Compose file is the source
  of truth. The two metrics that should drive any change are concurrent socket
  count and relay p50/p99 latency.
- **Logs** are read from Coolify's **Runtime Logs** view. There is no documented
  retention policy for the built-in views. The service writes structured JSON to
  stdout with a field allowlist that keeps content out of logs; if longer
  retention or alerting is needed, Coolify's log drains (Axiom, New Relic or a
  Fluent Bit destination) are the documented path. Metrics retention defaults to
  7 days.
- The host's disk holds both the Postgres volume and Coolify's own backups; see
  the backup schedule and retention below before assuming the backup path is
  large enough.

## Backups and restore

**Scheduled backups.** Coolify's scheduled database backup workflow is
engine-aware and uses `pg_dump --format=custom --no-acl --no-owner` for a
selected PostgreSQL database, written under `/data/coolify/backups` with
optional S3 upload and independent local/S3 retention. Configure it from the
database resource's **Backups** page: add a schedule, and set a retention that
matches the deployment cadence. A stopped database skips its run, so the
schedule is checked against the deployment cadence after any maintenance.

**[verify]** — confirm that the Compose `postgres` service exposes the
**Backups** and **Import Backup** pages on the running instance. Coolify
documents database components inside a service stack as supporting import; if
Backups is not offered for this service, take the dump from the host instead and
treat the Coolify UI path as unavailable:

```bash
docker exec <postgres-container> pg_dump --format=custom --no-acl --no-owner \
  --username "$POSTGRES_USER" --dbname supercode_remote > /path/on/host/backup.dump
```

**Storage-mount backups are not a database backup.** Coolify's volume-level
archives have no dashboard restore action; they are for retrieval. The control
plane holds no durable state of its own — everything lives in Postgres — but
that also means the Postgres backup is the only backup that matters.

### The restore drill

A backup that has not been restored is not a backup. This drill is a release
gate and is re-run at least quarterly, against a scratch database, never against
the production database.

1. Take a backup: **Back up now** on the schedule, or the `pg_dump` command
   above. Confirm the execution reports Success and a file size greater than
   zero.
2. Provision a scratch Postgres of the same major version (16). In Coolify,
   create a database resource, or run one from the Compose project with a
   different name and volume.
3. Restore. If the Coolify Import Backup flow is available, use it: choose the
   source (upload, server path or S3), review the file information and restore
   options, then run it. PostgreSQL restores run in one transaction, and
   "Replace objects that already exist" is off by default for a single-database
   restore — for a restore into an empty scratch database, that default is what
   you want; enable it only when intentionally replacing existing objects.
4. Confirm the schema version. Point a staging control plane at the scratch
   database with `DATABASE_URL`, run the migrate entry once
   (`bun run script/migrate.ts` from `packages/control`, which must report the
   schema as already current rather than applying anything), and read
   `/readyz`: `migrations` must be `current` and `schema_version` must match the
   deployed image.
5. Verify the data: row counts for `account`, `machine`, `machine_key` and
   `session_index` must be non-zero on a production-sized dump, and the
   `machine.account_id` foreign keys must resolve.
6. Confirm the application reads it: complete a login against the staging
   control plane pointed at the restored database.

Record the result below. Until the first successful drill is recorded, treat
backups as unproven.

| Drill | Date | Backup source | Restored into | Schema version | Row counts (account / machine / machine_key / session_index) | Login | Result |
| --- | --- | --- | --- | --- | --- | --- | --- |
| — | — | — | — | — | — | — | **not yet performed** |

## Rollback and rollout behaviour

**Rollback is a redeploy of the previous commit SHA through the normal
deployment path** — open the application's **Deployments**, select the last
good deployment, and redeploy it (or deploy the previous commit explicitly).

Why not the Rollback button: it deploys an older *retained image*, so it is only
available while that image is still retained ("Images to keep"), it deploys that
image with the *current* runtime configuration rather than the configuration the
commit shipped with, and — the reason this repository does not rely on it —
there are open community reports of Compose rollback being unreliable. The
button remains a convenience for a fast image swap; it is not the documented
procedure. **[verify]** — confirm on the running instance which of the two
actually works for this Compose application, and record the answer below.

Rollback safety has three parts:

- Images are built and tagged per commit, so "redeploy the previous SHA" is a
  deploy of the exact code that was running before.
- Migrations are forward-compatible with the previous release for one version
  (additive changes only), because a rollback cannot reverse a migration.
- The schema-version guard in the image refuses to start against a database
  migrated by a newer release, so an older image cannot silently run against a
  schema it does not understand.

**Rollout behaviour.** Docker Compose applications do not get Coolify's rolling
update path; Compose reconciles services itself, there is no documented
automatic rollback for a Compose health failure, and Coolify may stop the old
container before the new one is healthy. Expect a short control-plane outage on
every redeploy, and expect machine and client sockets to drop abruptly. That is
acceptable by design, not a claim of zero downtime: local execution continues on
each machine, the connector buffers what it produced while the control plane was
away, and clients replay from their anchor on reconnect — a reconnect, not a
lost turn. Nothing is lost with the control plane because the machine is the
store of record.

If a rollout goes wrong: diagnose from the deployment and runtime logs, then
either redeploy the previous SHA (code problem) or restore the database from the
backup taken before the migration (schema problem). The second is destructive
and loses data written after the backup, which is why the migration guard is
preferred to it.

## Availability limits of a single host

Stated plainly, not hidden:

- A redeploy is a short control-plane outage. Remote clients reconnect;
  machines keep running local work.
- Host failure is an outage until the host returns. Nothing here is replicated,
  and Coolify does not support adding a second server to a Compose application
  with persistent storage.
- Docker Swarm is deprecated and slated for removal in Coolify v5, so it is not
  a scaling path. v5 is announced to bring native Compose replicas; re-verify
  rollout behaviour when it ships.
- A second control-plane replica would need a shared fan-out channel (Redis)
  plus sticky routing for sockets, and Redis is not covered by Coolify's
  scheduled database backups. Out of scope until there is a demonstrated need.

## Staging and production

Two environments in one Coolify project, with separate resources:

| | Production | Staging |
| --- | --- | --- |
| Database | its own Postgres service | its own Postgres service |
| Domain | public, indexable | separate hostname, marked **Noindex** |
| Secrets | own `SESSION_SECRET` (generated) | own `SESSION_SECRET` (generated) |
| `PUBLIC_BASE_URL` | production origin | staging origin |

Use environment-scoped shared variables (`{{environment.DATABASE_URL}}` and
friends) so the two environments cannot accidentally share a database or a
signing secret. A machine can be paired to both, which is how the two-machine
acceptance run is done safely: staging is where a migration failure, a rollback
or a restore drill is exercised first.

## Verification record

Every **[verify]** item in the plan, plus the ones this deployment introduced,
with what to check. Fill the deployment record in first, then work down the
table; keep the results with the instance.

### Deployment record

| Field | Value |
| --- | --- |
| Instance / project / environment | |
| Coolify version | |
| Coolify version the deployment section was written against | 4.4.6 |
| First deploy revision | |
| Control domain and internal port | |
| Proxy timeout values used (read / write / idle) | |
| Date | |

### Checklist

| # | What to verify | How to check | Result |
| --- | --- | --- | --- |
| 1 | Proxy responding timeouts are raised | Hold one machine socket and one client socket open over a quiet period longer than the default 60 s; no close, no reconnect. First thing to check if connections drop after a minute of quiet. | not yet checked |
| 2 | Forwarded proto/host handling | Log in over the public HTTPS domain; pairing and ticket URLs must come back with `https://` and the public hostname. | not yet checked |
| 3 | Which rollback affordance works for this Compose app | Try the Rollback button, then a redeploy of the previous commit SHA; record which one produced a running deployment. | not yet checked |
| 4 | Build context resolves to the repository root | Deployment log: the image build must find `package.json`, `bun.lock` and the workspace manifests. If it fails with the context escaping the repository (a known Coolify Compose issue when the file is in a subfolder), move the Compose file or adjust the build command as the log suggests. | not yet checked |
| 5 | The domain routes to container port 3000 | Open the public domain; `GET /healthz` must answer from the deployed container. If Coolify infers port 80, set the internal port on the domain entry (or use `SERVICE_FQDN_CONTROL_3000`). | not yet checked |
| 6 | The Compose Postgres exposes Backups / Import Backup | Open the `postgres` service; both pages must be present. If not, use the host `pg_dump` command in this document. | not yet checked |
| 7 | `SOURCE_COMMIT` reaches the container | `GET /healthz` must report the deployed commit, not `unknown` or `dev`. | not yet checked |
| 8 | `exclude_from_hc: true` is honoured | The `migrate` service must exit 0 without holding the application unhealthy. | not yet checked |
| 9 | Restore drill | The drill above, recorded in the drill table, with a login against the restored database. | not yet performed |
| 10 | Google sign-in end to end | With `AUTH_GOOGLE_ID` / `AUTH_GOOGLE_SECRET` set and the exact redirect URI registered in the Google console: sign in from the app on a real device. The browser must leave for `accounts.google.com` and return to `supercode://`; `/api/remote/account/me` must then work with the returned access token. | not yet performed |
| 11 | Google refuses what it should | An identity from outside `GOOGLE_ALLOWED_DOMAINS`, and an unverified Google email against an existing password account, must both end at the app with a refusal (`?error=domain_not_allowed` / `?error=email_unverified`) and leave the account untouched. Covered by `packages/control/test/google.test.ts` (injected verifier); re-check against a real client id where staging allows it. | automated cases pass |
