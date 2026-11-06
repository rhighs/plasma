import { EOL } from "node:os"
import { readFile } from "node:fs/promises"
import { Effect } from "effect"
import { parse } from "jsonc-parser"
import { ConfigACLP } from "@plasma/schema/config/aclp"
import { Global } from "@plasma/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { resolveConfigPath } from "../mcp/add"

type Provider = {
  command?: string[]
  required?: boolean
  enabled?: boolean
  events?: string[]
  input_fields?: string[]
}

export function row(id: string, provider: Provider, width: number) {
  const events = provider.events ?? []
  const fields = provider.input_fields ?? []
  return [
    `${provider.enabled === false ? "○" : "✓"} ${id.padEnd(width)}  ${(provider.command ?? []).join(" ")}`,
    provider.required ? "  (required)" : "",
    `  profiles: ${ConfigACLP.profiles(provider).join(", ")}`,
    events.length ? `  events: ${events.join(", ")}` : "",
    fields.length ? `  fields: ${fields.join(", ")}` : "",
  ].join("")
}

export default Runtime.handler(
  Commands.commands.aclp.commands.list,
  Effect.fn("cli.aclp.list")(function* () {
    const global = yield* Global.Service
    const files = yield* Effect.promise(() =>
      Promise.all([global.config, process.cwd()].map((dir) => resolveConfigPath(dir))),
    )
    const docs = yield* Effect.promise(() =>
      Promise.all(files.map((file) => readFile(file, "utf8").then(parse, () => undefined))),
    )
    const providers = new Map<string, Provider>(
      docs.flatMap((doc) => Object.entries((doc?.aclp?.providers ?? {}) as Record<string, Provider>)),
    )
    if (providers.size === 0) {
      process.stdout.write("No context providers configured" + EOL)
      return
    }
    const rows = Array.from(providers).toSorted(([a], [b]) => a.localeCompare(b))
    const width = Math.max(...rows.map(([id]) => id.length))
    process.stdout.write(rows.map(([id, provider]) => row(id, provider, width)).join(EOL) + EOL)
  }),
)
