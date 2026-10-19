import {
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  createSupercodeTransport,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { commitColorThemeEntry } from "./appearance"
import { committedColorTheme, loadColorThemeId } from "./colorTheme"

export type ColorThemeSync = "unchanged" | "updated" | "removed" | "offline"

export async function syncColorTheme(
  transport: Pick<SupercodeTransport, "connect" | "themes">,
): Promise<ColorThemeSync> {
  const id = loadColorThemeId()
  if (!id) return "unchanged"
  const list = await transport.connect().then(
    (state) => (state === "connected" ? transport.themes() : undefined),
    () => undefined,
  )
  if (!list) return "offline"
  const found = list.themes.find((t) => t.id === id)
  if (!found) {
    commitColorThemeEntry(null)
    return "removed"
  }
  if (JSON.stringify(found) === JSON.stringify(committedColorTheme())) return "unchanged"
  commitColorThemeEntry(found)
  return "updated"
}

export function startColorThemeSync(
  transport: Pick<SupercodeTransport, "connect" | "themes"> = createSupercodeTransport(),
) {
  const run = () => void syncColorTheme(transport)
  run()
  window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, run)
  window.addEventListener("focus", run)
  return () => {
    window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, run)
    window.removeEventListener("focus", run)
  }
}
