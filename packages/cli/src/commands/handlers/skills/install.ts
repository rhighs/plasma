import { EOL } from "node:os"
import { Effect } from "effect"
import { Global } from "@supercode/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { Skills, type Found } from "./store"

export default Runtime.handler(
  Commands.commands.skills.commands.install,
  Effect.fn("cli.skills.install")(function* (input) {
    const global = yield* Global.Service
    const installed = yield* Effect.tryPromise(() =>
      Skills.install({
        input: input.source,
        global: input.global,
        skills: input.skill,
        yes: input.yes,
        force: input.force,
        home: global.home,
        cwd: process.cwd(),
        ...(process.stdin.isTTY && process.stdout.isTTY ? { select } : {}),
      }),
    )
    process.stdout.write(installed.map((item) => `Installed ${item.name} -> ${item.dir}`).join(EOL) + EOL)
  }),
)

async function select(found: readonly Found[]) {
  const { isCancel, multiselect } = await import("@clack/prompts")
  const picked = await multiselect({
    message: "Select skills to install",
    options: found.map((item) => ({ value: item.name, label: item.name, hint: item.description })),
    required: true,
  })
  if (isCancel(picked)) throw new Error("Cancelled")
  return found.filter((item) => picked.includes(item.name))
}
