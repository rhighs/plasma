import { createCliRenderer } from "@opentui/core"
import { applyKittyKeyboard, kittyKeyboardOptions } from "../../src/util/renderer"

// Runs inside a PTY: starts a real renderer with the configured Kitty setting, then toggles it live twice.
const enabled = process.argv[2] === "on"
const mark = (name: string) => process.stdout.write(`\n@@${name}@@\n`)
const renderer = await createCliRenderer({
  useKittyKeyboard: kittyKeyboardOptions(enabled),
  exitOnCtrlC: false,
  useThread: false,
  autoFocus: false,
})
const deadline = Date.now() + 5_000
while (!renderer.capabilities?.kitty_keyboard && Date.now() < deadline) await Bun.sleep(20)
await Bun.sleep(100)
mark("started")
applyKittyKeyboard(renderer, !enabled)
mark("toggled")
applyKittyKeyboard(renderer, enabled)
mark("restored")
renderer.destroy()
