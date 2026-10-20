export * as HarnessProfile from "./profile.js"

import { Effect } from "effect"
import { Environment } from "../environment/index.js"

/** Server-local profile filesystem check used only after lexical config admission. */
export type DirectoryValidator = (profile: string) => Effect.Effect<boolean>

/**
 * Accepts a directory or a symlink resolving to one. Files, missing paths, and
 * filesystem failures are all unavailable configuration without leaking the
 * configured path through a caller's error channel.
 */
export function directoryValidator(files: Environment.Files): DirectoryValidator {
  return (profile) =>
    Environment.typeFollowing(files, profile).pipe(
      Effect.map((type) => type === "directory"),
      Effect.catch(() => Effect.succeed(false)),
    )
}
