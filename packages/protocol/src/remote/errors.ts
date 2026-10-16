import { Schema } from "effect"

/** Raised when a pairing user code is unknown, expired, or already consumed. */
export class PairingRequestNotFoundError extends Schema.TaggedError<PairingRequestNotFoundError>()(
  "PairingRequestNotFoundError",
  { message: Schema.String },
  { httpApiStatus: 404 },
) {}

/** Raised when a machine is unknown to this account, or was revoked. */
export class MachineNotFoundError extends Schema.TaggedError<MachineNotFoundError>()(
  "MachineNotFoundError",
  { message: Schema.String },
  { httpApiStatus: 404 },
) {}

/** Raised when a challenge nonce is unknown, expired, or already consumed. */
export class ChallengeInvalidError extends Schema.TaggedError<ChallengeInvalidError>()(
  "ChallengeInvalidError",
  { message: Schema.String },
  { httpApiStatus: 401 },
) {}

/**
 * Raised when a caller exceeds a bounded attempt budget. The bucket that
 * tripped is named so the client can say which action was throttled.
 */
export class RateLimitedError extends Schema.TaggedError<RateLimitedError>()(
  "RateLimitedError",
  { message: Schema.String, bucket: Schema.String, retry_after_seconds: Schema.Int },
  { httpApiStatus: 429 },
) {}

/** Raised when a pairing request exists but the caller is not the account that owns it. */
export class PairingOwnershipError extends Schema.TaggedError<PairingOwnershipError>()(
  "PairingOwnershipError",
  { message: Schema.String },
  { httpApiStatus: 403 },
) {}

/** Raised when a deployment has no Google client credentials; sign-in is then off. */
export class GoogleSignInDisabledError extends Schema.TaggedError<GoogleSignInDisabledError>()(
  "GoogleSignInDisabledError",
  { message: Schema.String },
  { httpApiStatus: 503 },
) {}
