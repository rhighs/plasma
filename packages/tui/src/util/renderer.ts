import { buildKittyKeyboardFlags, type CliRenderer } from "@opentui/core"

export function destroyRenderer(renderer: Pick<CliRenderer, "isDestroyed" | "setTerminalTitle" | "destroy">) {
  renderer.setTerminalTitle("")
  if (renderer.isDestroyed) return
  renderer.destroy()
}

/** Startup renderer option. Zero flags skip the Kitty push and leave the modifyOtherKeys fallback enabled. */
export function kittyKeyboardOptions(enabled: boolean) {
  return enabled ? {} : { disambiguate: false, alternateKeys: false }
}

export function applyKittyKeyboard(
  renderer: Pick<CliRenderer, "useKittyKeyboard" | "capabilities" | "enableKittyKeyboard" | "disableKittyKeyboard">,
  enabled: boolean,
) {
  if (renderer.useKittyKeyboard === enabled) return
  // The stored flags only take effect when the terminal is set up again, e.g. after a suspend; push or pop now.
  renderer.useKittyKeyboard = enabled
  if (!renderer.capabilities?.kitty_keyboard) return
  if (enabled) renderer.enableKittyKeyboard(buildKittyKeyboardFlags(kittyKeyboardOptions(true)))
  else renderer.disableKittyKeyboard()
}
