export * as SessionShell from "./shell.js"

import type { Session } from "@supercode/schema/session"
import { Effect } from "effect"
import { Instance } from "../instance/service.js"
import { Plugin } from "../plugin/service.js"
import { Shell } from "../shell.js"
import { ShellResult } from "../shell/result.js"
import { ToolOutput } from "../tool-output.js"

export const start = Effect.fn("SessionShell.start")(function* (input: { session: Session.Info; command: string }) {
  const instances = yield* Instance.Service
  const shell = yield* Plugin.awaitActivation.pipe(Effect.andThen(Shell.Service), instances.provide(input.session))
  const info = yield* shell.create({
    command: input.command,
    cwd: input.session.location.directory,
    timeout: 0,
    metadata: { sessionID: input.session.id, background: true },
  })
  // Keep completion tied to the original shell even if the Session moves.
  return {
    info,
    result: shell.result(info),
    // The output enters model context, so keep the tail within the tool output budget.
    output: shell.output(info.id, { cursor: Number.MAX_SAFE_INTEGER }).pipe(
      Effect.flatMap((latest) =>
        shell
          .output(info.id, {
            cursor: Math.max(0, latest.size - ToolOutput.MAX_BYTES),
            limit: ToolOutput.MAX_BYTES,
          })
          .pipe(Effect.map((page) => ({ ...page, truncated: latest.size > ToolOutput.MAX_BYTES }))),
      ),
      Effect.catchTag("Shell.NotFoundError", () => Effect.succeed(ShellResult.unavailable)),
    ),
  }
})
