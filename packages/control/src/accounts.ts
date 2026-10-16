export * as Accounts from "./accounts.js"

import { ConflictError, UnauthorizedError } from "@supercode/protocol/errors"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { Context, DateTime, Effect, Layer } from "effect"
import { Audit } from "./audit/audit.js"
import type { ControlConfig } from "./config.js"
import { Database, ms } from "./db.js"
import { Tokens } from "./tokens.js"

/**
 * A fixed hash used to spend the same work on an unknown email as on a known
 * one, so login latency does not reveal whether an account exists.
 */
let decoyHash: Promise<string> | undefined
const decoy = () => (decoyHash ??= Bun.password.hash("decoy-password-placeholder", { algorithm: "argon2id" }))

interface AccountRow {
  readonly id: string
  readonly email: string
  /** NULL for an account that signs in with Google only. */
  readonly password_hash: string | null
  readonly google_subject: string | null
  readonly created_at: unknown
}

interface SessionRow {
  readonly id: string
  readonly account_id: string
  readonly label: string | null
  readonly platform: string | null
  readonly refresh_hash: string
  readonly previous_refresh_hash: string | null
  readonly created_at: unknown
  readonly last_used_at: unknown
  readonly expires_at: unknown
  readonly revoked_at: unknown
}

export interface Issued {
  readonly account: RemoteAccount.Info
  readonly tokens: RemoteAccount.Tokens
  readonly loginSessionID: RemoteAccount.LoginSessionID
}

/**
 * A Google identity the sign-in flow has already admitted: a stable subject
 * and a verified email address. Admission — signature, issuer, audience,
 * `email_verified` and the domain allowlist — happens where Google's answer
 * enters the control plane, before anything reaches this row layer.
 */
export interface GoogleIdentity {
  readonly subject: string
  readonly email: string
}

export interface Interface {
  readonly register: (
    input: RemoteAccount.RegisterInput,
  ) => Effect.Effect<Issued, ConflictError>
  readonly login: (input: RemoteAccount.LoginInput) => Effect.Effect<Issued, UnauthorizedError>
  /**
   * Opens a login session for an admitted Google identity, adopting the
   * account with the same verified email when one exists.
   */
  readonly loginWithGoogle: (
    identity: GoogleIdentity,
    device: RemoteAccount.Device | undefined,
  ) => Effect.Effect<Issued, ConflictError>
  readonly refresh: (input: RemoteAccount.RefreshInput) => Effect.Effect<Issued, UnauthorizedError>
  readonly me: (accountID: RemoteAccount.ID) => Effect.Effect<RemoteAccount.Info, UnauthorizedError>
  readonly sessions: (accountID: RemoteAccount.ID) => Effect.Effect<ReadonlyArray<RemoteAccount.LoginSessionInfo>>
  readonly revokeSession: (accountID: RemoteAccount.ID, sessionID: RemoteAccount.LoginSessionID) => Effect.Effect<void>
  readonly logout: (sessionID: RemoteAccount.LoginSessionID) => Effect.Effect<void>
  /** Loads the login session named by an access token, rejecting revoked and expired ones. */
  readonly authorize: (
    accountID: RemoteAccount.ID,
    sessionID: RemoteAccount.LoginSessionID,
    now: number,
  ) => Effect.Effect<RemoteAccount.Info, UnauthorizedError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Accounts") {}

const unauthorized = (message: string) => new UnauthorizedError({ message })

export function make(
  config: ControlConfig.Info,
): Effect.Effect<Interface, never, Database.Service | Audit.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service
    const audit = yield* Audit.Service
    const now = () => Date.now()
    // Schema timestamps decode to DateTime.Utc; the wire form is epoch millis.
    const at = (millis: number) => DateTime.makeUnsafe(millis)

    const toInfo = (row: AccountRow): RemoteAccount.Info => ({
      id: RemoteAccount.ID.make(row.id),
      email: RemoteAccount.Email.make(row.email),
      created: at(ms(row.created_at)),
    })

    /** Access half of a token pair. The refresh half is minted where it is stored. */
    const mintAccess = (accountID: string, loginSessionID: string) => {
      const accessExpiresAt = now() + config.accessTokenTtlSeconds * 1000
      return {
        access: Tokens.mintAccess(config.sessionSecret, { sub: accountID, sid: loginSessionID, exp: accessExpiresAt }),
        access_expires_at: at(accessExpiresAt),
      }
    }

    const openSession = (
      account: RemoteAccount.Info,
      device: RemoteAccount.Device | undefined,
    ): Effect.Effect<Issued> =>
      Effect.gen(function* () {
        const id = RemoteAccount.LoginSessionID.create()
        const refresh = Tokens.newRefreshToken()
        const created = now()
        const refreshExpiresAt = created + config.refreshTokenTtlDays * 24 * 60 * 60 * 1000
        yield* Effect.promise(() =>
          db.sql`
            INSERT INTO login_session (id, account_id, label, platform, refresh_hash, created_at, last_used_at, expires_at)
            VALUES (${id}, ${account.id}, ${device?.label ?? null}, ${device?.platform ?? null}, ${refresh.hash}, ${created}, ${created}, ${refreshExpiresAt})
          `,
        ).pipe(Effect.orDie)
        const tokens: RemoteAccount.Tokens = {
          ...mintAccess(account.id, id),
          refresh: refresh.token,
          refresh_expires_at: at(refreshExpiresAt),
        }
        return { account, tokens, loginSessionID: id }
      })

    const selectAccountByEmail = (emailLower: string) =>
      Effect.promise(
        () =>
          db.sql`SELECT id, email, password_hash, google_subject, created_at FROM account WHERE email_lower = ${emailLower} LIMIT 1` as Promise<
            ReadonlyArray<AccountRow>
          >,
      ).pipe(Effect.orDie)

    const selectAccountByGoogleSubject = (subject: string) =>
      Effect.promise(
        () =>
          db.sql`SELECT id, email, password_hash, google_subject, created_at FROM account WHERE google_subject = ${subject} LIMIT 1` as Promise<
            ReadonlyArray<AccountRow>
          >,
      ).pipe(Effect.orDie)

    const register: Interface["register"] = (input) =>
      Effect.gen(function* () {
        const emailLower = input.email.toLowerCase()
        const existing = yield* selectAccountByEmail(emailLower)
        if (existing.length > 0)
          return yield* Effect.fail(
            new ConflictError({ message: "An account with that email already exists" }),
          )
        const id = RemoteAccount.ID.create()
        const created = now()
        const hash = yield* Effect.promise(() =>
          Bun.password.hash(input.password, { algorithm: "argon2id" }),
        ).pipe(Effect.orDie)
        const inserted = yield* Effect.promise(
          () =>
            db.sql`
              INSERT INTO account (id, email, email_lower, password_hash, created_at)
              VALUES (${id}, ${input.email}, ${emailLower}, ${hash}, ${created})
              ON CONFLICT (email_lower) DO NOTHING
              RETURNING id, email, password_hash, google_subject, created_at
            ` as Promise<ReadonlyArray<AccountRow>>,
        ).pipe(Effect.orDie)
        const row = inserted[0]
        // The unique index, not the earlier read, is what decides a race.
        if (row === undefined)
          return yield* Effect.fail(new ConflictError({ message: "An account with that email already exists" }))
        const issued = yield* openSession(toInfo(row), input.device)
        yield* audit.record({
          accountID: issued.account.id,
          actor: "account",
          action: "account.register",
          target: issued.account.id,
          result: "ok",
        })
        return issued
      })

    const login: Interface["login"] = (input) =>
      Effect.gen(function* () {
        const rows = yield* selectAccountByEmail(input.email.toLowerCase())
        const row = rows[0]
        const verified = yield* Effect.promise(async () => {
          // A Google-only account has no password to verify; it still spends
          // the decoy hash so its latency is indistinguishable from any other
          // account, and it can never match because nothing is compared.
          if (row === undefined || row.password_hash === null) {
            await Bun.password.verify(input.password, await decoy())
            return false
          }
          return Bun.password.verify(input.password, row.password_hash)
        }).pipe(Effect.orDie)
        if (!verified || row === undefined)
          return yield* Effect.fail(unauthorized("Incorrect email or password"))
        const issued = yield* openSession(toInfo(row), input.device)
        yield* audit.record({
          accountID: issued.account.id,
          actor: "account",
          action: "login_session.create",
          target: issued.loginSessionID,
          result: "ok",
        })
        return issued
      })

    /**
     * Adopts or creates the account a Google identity signs in as.
     *
     * One account per normalized email, as for password sign-in: an identity
     * whose verified address already exists links to that row, which is how
     * someone registered before Google sign-in keeps their machines and
     * sessions. A new address creates the row. The unique indexes decide the
     * races; the reads only name the loser.
     */
    const adoptGoogleIdentity = (
      identity: GoogleIdentity,
      emailLower: string,
    ): Effect.Effect<AccountRow, ConflictError> =>
      Effect.gen(function* () {
        if ((yield* selectAccountByEmail(emailLower)).length === 0) {
          const id = RemoteAccount.ID.create()
          const inserted = (yield* Effect.promise(
            () =>
              db.sql`
                INSERT INTO account (id, email, email_lower, password_hash, google_subject, created_at)
                VALUES (${id}, ${identity.email}, ${emailLower}, NULL, ${identity.subject}, ${now()})
                ON CONFLICT (email_lower) DO NOTHING
                RETURNING id, email, password_hash, google_subject, created_at
              ` as Promise<ReadonlyArray<AccountRow>>,
          ).pipe(Effect.orDie)) as ReadonlyArray<AccountRow>
          const created = inserted[0]
          if (created !== undefined) {
            yield* audit.record({
              accountID: created.id,
              actor: "account",
              action: "account.register",
              target: created.id,
              result: "ok",
            })
            return created
          }
          // A concurrent sign-in created the row between the read and the
          // insert; fall through and link against whatever won.
        }

        const existing = (yield* selectAccountByEmail(emailLower))[0]
        if (existing === undefined)
          return yield* Effect.fail(
            new ConflictError({ message: "The account for this email could not be read back" }),
          )
        if (existing.google_subject === identity.subject) return existing
        if (existing.google_subject !== null)
          return yield* Effect.fail(
            new ConflictError({ message: "That account is already linked to a different Google identity" }),
          )

        const linked = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE account SET google_subject = ${identity.subject}
              WHERE id = ${existing.id} AND google_subject IS NULL
              RETURNING id, email, password_hash, google_subject, created_at
            ` as Promise<ReadonlyArray<AccountRow>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<AccountRow>
        const row = linked[0]
        if (row === undefined) {
          // Another request linked this account first. Only the same identity
          // may continue to it; anything else is a conflict, not a takeover.
          const owner = (yield* selectAccountByGoogleSubject(identity.subject))[0]
          if (owner !== undefined && owner.id === existing.id) return owner
          return yield* Effect.fail(
            new ConflictError({ message: "That account is already linked to a different Google identity" }),
          )
        }
        yield* audit.record({
          accountID: row.id,
          actor: "account",
          action: "account.google_link",
          target: row.id,
          result: "ok",
        })
        return row
      })

    const loginWithGoogle: Interface["loginWithGoogle"] = (identity, device) =>
      Effect.gen(function* () {
        const linked = (yield* selectAccountByGoogleSubject(identity.subject))[0]
        const row =
          linked === undefined ? yield* adoptGoogleIdentity(identity, identity.email.toLowerCase()) : linked
        const issued = yield* openSession(toInfo(row), device)
        yield* audit.record({
          accountID: issued.account.id,
          actor: "account",
          action: "login_session.create",
          target: issued.loginSessionID,
          result: "ok",
        })
        return issued
      })

    const loadSession = (sessionID: string) =>
      Effect.promise(
        () =>
          db.sql`SELECT * FROM login_session WHERE id = ${sessionID} LIMIT 1` as Promise<ReadonlyArray<SessionRow>>,
      ).pipe(Effect.orDie)

    const rotate = (row: SessionRow): Effect.Effect<RemoteAccount.Info, UnauthorizedError> =>
      Effect.gen(function* () {
        const timestamp = now()
        if (row.revoked_at !== null) return yield* Effect.fail(unauthorized("This device was revoked"))
        if (ms(row.expires_at) <= timestamp) return yield* Effect.fail(unauthorized("This device session expired"))
        const account = yield* selectAccountById(row.account_id)
        return account
      })

    const selectAccountById = (accountID: string): Effect.Effect<RemoteAccount.Info, UnauthorizedError> =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () =>
            db.sql`SELECT id, email, password_hash, google_subject, created_at, disabled_at FROM account WHERE id = ${accountID} LIMIT 1` as Promise<
              ReadonlyArray<AccountRow & { disabled_at: unknown }>
            >,
        ).pipe(Effect.orDie)) as ReadonlyArray<AccountRow & { disabled_at: unknown }>
        const row = rows[0]
        if (row === undefined || row.disabled_at !== null)
          return yield* Effect.fail(unauthorized("This account is unavailable"))
        return toInfo(row)
      })

    const refresh: Interface["refresh"] = (input) =>
      Effect.gen(function* () {
        const hash = Tokens.hashToken(input.refresh)
        const rows = (yield* Effect.promise(
          () =>
            db.sql`
              SELECT * FROM login_session
              WHERE refresh_hash = ${hash} OR previous_refresh_hash = ${hash}
              LIMIT 1
            ` as Promise<ReadonlyArray<SessionRow>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<SessionRow>
        const row = rows[0]
        if (row === undefined) return yield* Effect.fail(unauthorized("Unknown refresh token"))
        // A token that was already rotated is a replay: assume theft and revoke the device.
        if (row.previous_refresh_hash !== null && Tokens.sameHash(row.previous_refresh_hash, hash)) {
          yield* Effect.promise(
            () => db.sql`UPDATE login_session SET revoked_at = ${now()} WHERE id = ${row.id} AND revoked_at IS NULL`,
          ).pipe(Effect.orDie)
          yield* audit.record({
            accountID: row.account_id,
            actor: "account",
            action: "login_session.replay_revoked",
            target: row.id,
            result: "revoked",
          })
          return yield* Effect.fail(unauthorized("This refresh token was already used; the device was signed out"))
        }
        const account = yield* rotate(row)
        const next = Tokens.newRefreshToken()
        const timestamp = now()
        yield* Effect.promise(
          () =>
            db.sql`
              UPDATE login_session
              SET refresh_hash = ${next.hash}, previous_refresh_hash = ${row.refresh_hash}, last_used_at = ${timestamp}
              WHERE id = ${row.id}
            `,
        ).pipe(Effect.orDie)
        const sessionID = RemoteAccount.LoginSessionID.make(row.id)
        const tokens: RemoteAccount.Tokens = {
          ...mintAccess(account.id, sessionID),
          refresh: next.token,
          refresh_expires_at: at(ms(row.expires_at)),
        }
        yield* audit.record({
          accountID: account.id,
          actor: "account",
          action: "login_session.rotate",
          target: sessionID,
          result: "ok",
        })
        return { account, tokens, loginSessionID: sessionID }
      })

    const authorize: Interface["authorize"] = (accountID, sessionID, timestamp) =>
      Effect.gen(function* () {
        const rows = yield* loadSession(sessionID)
        const row = rows[0]
        if (row === undefined || row.account_id !== accountID) return yield* Effect.fail(unauthorized("Unknown session"))
        return yield* rotate(row)
      })

    const me: Interface["me"] = (accountID) => selectAccountById(accountID)

    const sessions: Interface["sessions"] = (accountID) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () =>
            db.sql`
              SELECT id, account_id, label, platform, created_at, last_used_at, expires_at
              FROM login_session
              WHERE account_id = ${accountID} AND revoked_at IS NULL
              ORDER BY last_used_at DESC
            ` as Promise<ReadonlyArray<SessionRow>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<SessionRow>
        return rows.map((row) => ({
          id: RemoteAccount.LoginSessionID.make(row.id),
          ...(row.label === null ? {} : { label: row.label }),
          ...(row.platform === null ? {} : { platform: row.platform }),
          created: at(ms(row.created_at)),
          last_used: at(ms(row.last_used_at)),
          expires: at(ms(row.expires_at)),
        }))
      })

    const revokeSession: Interface["revokeSession"] = (accountID, sessionID) =>
      Effect.gen(function* () {
        const revoked = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE login_session SET revoked_at = ${now()}
              WHERE id = ${sessionID} AND account_id = ${accountID} AND revoked_at IS NULL
              RETURNING id
            ` as Promise<ReadonlyArray<{ id: string }>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ id: string }>
        // Only a session that actually changed state is an audit fact; a
        // repeated revoke is a no-op, not a second event.
        if (revoked[0] === undefined) return
        yield* audit.record({
          accountID,
          actor: "account",
          action: "login_session.revoke",
          target: sessionID,
          result: "ok",
        })
      })

    const logout: Interface["logout"] = (sessionID) =>
      Effect.gen(function* () {
        const revoked = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE login_session SET revoked_at = ${now()}
              WHERE id = ${sessionID} AND revoked_at IS NULL
              RETURNING account_id
            ` as Promise<ReadonlyArray<{ account_id: string }>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ account_id: string }>
        const row = revoked[0]
        if (row === undefined) return
        yield* audit.record({
          accountID: row.account_id,
          actor: "account",
          action: "login_session.logout",
          target: sessionID,
          result: "ok",
        })
      })

    return {
      register,
      login,
      loginWithGoogle,
      refresh,
      me,
      sessions,
      revokeSession,
      logout,
      authorize,
    } satisfies Interface
  })
}

export function layer(config: ControlConfig.Info) {
  return Layer.effect(Service, make(config))
}
