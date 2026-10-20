import { EOL } from "node:os"
import { readFile } from "node:fs/promises"
import { Effect } from "effect"
import { parse } from "jsonc-parser"
import { Global } from "@supercode/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { resolveConfigPath } from "../mcp/add"

type Provider = { command?: string[]; required?: boolean; enabled?: boolean }

export default Runtime.handler(
  Commands.commands.csp.commands.list,
  Effect.fn("cli.csp.list")(function* () {
    const global = yield* Global.Service
    const files = yield* Effect.promise(() =>
      Promise.all([global.config, process.cwd()].map((dir) => resolveConfigPath(dir))),
    )
    const docs = yield* Effect.promise(() =>
      Promise.all(files.map((file) => readFile(file, "utf8").then(parse, () => undefined))),
    )
    const providers = new Map<string, Provider>(
      docs.flatMap((doc) => Object.entries((doc?.csp?.providers ?? {}) as Record<string, Provider>)),
    )
    if (providers.size === 0) {
      process.stdout.write("No context providers configured" + EOL)
      return
    }
    const rows = Array.from(providers).toSorted(([a], [b]) => a.localeCompare(b))
    const width = Math.max(...rows.map(([id]) => id.length))
    process.stdout.write(
      rows
        .map(
          ([id, provider]) =>
            `${provider.enabled === false ? "○" : "✓"} ${id.padEnd(width)}  ${(provider.command ?? []).join(" ")}${provider.required ? "  (required)" : ""}`,
        )
        .join(EOL) + EOL,
    )
  }),
)
