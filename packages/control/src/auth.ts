export * as Auth from "./auth.js"

import { UnauthorizedError } from "@supercode/protocol/errors"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { Effect } from "effect"
import type { Accounts } from "./accounts.js"
import { Tokens } from "./tokens.js"

/** Web sends the access token in an httpOnly cookie, mobile sends a bearer header; both resolve to the same login session row. */
export const accessCookie = "sc_remote_access"
export const refreshCookie = "sc_remote_refresh"

export interface Principal {
  readonly accountID: RemoteAccount.ID
  readonly loginSessionID: RemoteAccount.LoginSessionID
}

export interface RequestHeaders {
  readonly authorization: string | undefined
  readonly cookie: string | undefined
}

export function readCookie(header: string | undefined, name: string): string | undefined {
  if (header === undefined) return undefined
  for (const part of header.split(";")) {
    const index = part.indexOf("=")
    if (index === -1) continue
    if (part.slice(0, index).trim() !== name) continue
    return decodeURIComponent(part.slice(index + 1).trim())
  }
  return undefined
}

export function extractToken(headers: RequestHeaders): string | undefined {
  const authorization = headers.authorization
  if (authorization !== undefined && /^bearer\s+/i.test(authorization))
    return authorization.replace(/^bearer\s+/i, "").trim()
  return readCookie(headers.cookie, accessCookie)
}

export const unauthorized = (message: string) => new UnauthorizedError({ message })

/** Resolves the caller. The login session row, not token expiry, decides whether a revoked device is still allowed. */
export const resolve = (
  accounts: Accounts.Interface,
  secret: string,
  headers: RequestHeaders,
): Effect.Effect<Principal, UnauthorizedError> =>
  Effect.gen(function* () {
    const token = extractToken(headers)
    if (token === undefined) return yield* Effect.fail(unauthorized("Missing access token"))
    const claims = Tokens.verifyAccess(secret, token, Date.now())
    if (claims === undefined) return yield* Effect.fail(unauthorized("Invalid or expired access token"))
    const accountID = RemoteAccount.ID.make(claims.sub)
    const loginSessionID = RemoteAccount.LoginSessionID.make(claims.sid)
    yield* accounts.authorize(accountID, loginSessionID, Date.now())
    return { accountID, loginSessionID }
  })
