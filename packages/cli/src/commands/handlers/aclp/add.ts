import { EOL } from "node:os"
import { readFile, writeFile } from "node:fs/promises"
import { Effect, Option } from "effect"
import { applyEdits, modify } from "jsonc-parser"
import { Global } from "@plasma/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { resolveConfigPath } from "../mcp/add"

export default Runtime.handler(
  Commands.commands.aclp.commands.add,
  Effect.fn("cli.aclp.add")(function* (input) {
    // The CLI framework strands `--` operands on the root command, so read the provider command from argv.
    const dash = process.argv.indexOf("--")
    const command = dash === -1 ? [...input.command] : process.argv.slice(dash + 1)
    if (command.length === 0) return yield* Effect.fail(new Error("Provide the provider command after --"))
    const env = Option.getOrUndefined(input.env)
    const global = yield* Global.Service
    const file = yield* Effect.promise(() => resolveConfigPath(input.global ? global.config : process.cwd()))
    const provider = {
      command,
      ...(env ? { env } : {}),
      ...(input.event.length ? { events: [...new Set(input.event)] } : {}),
      ...(input.inputField.length ? { input_fields: [...new Set(input.inputField)] } : {}),
      ...(input.required ? { required: true } : {}),
    }
    yield* Effect.promise(() => write(file, input.name, provider))
    process.stdout.write(`Context provider "${input.name}" added to ${file}` + EOL)
  }),
)

export async function write(file: string, name: string, provider: unknown) {
  const text = await readFile(file, "utf8").catch((error) => {
    if (typeof error === "object" && error !== null && "code" in error && error.code === "ENOENT") return "{}"
    throw error
  })
  const edits = modify(text, ["aclp", "providers", name], provider, {
    formattingOptions: { tabSize: 2, insertSpaces: true },
  })
  await writeFile(file, applyEdits(text, edits))
}
