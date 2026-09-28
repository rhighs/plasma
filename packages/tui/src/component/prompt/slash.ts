import type { KeymapCommand } from "../../context/keymap"
import { promptOffsetWidth } from "../../prompt/display"

export type SlashToken = { name: string; end: number; known: boolean }

export function slashNames(commands: readonly KeymapCommand[], server: readonly { name: string }[]) {
  const names = new Set<string>()
  for (const cmd of commands) {
    if (!cmd.slash) continue
    names.add(cmd.slash.name)
    for (const alias of cmd.slash.aliases ?? []) names.add(alias)
  }
  for (const cmd of server) names.add(cmd.name)
  return names
}

export function slashToken(text: string, names: ReadonlySet<string>): SlashToken | undefined {
  const match = /^\/([^\s/]+)(\s|$)/.exec(text)
  if (!match) return
  const name = match[1]!
  const end = promptOffsetWidth(`/${name}`)
  if (names.has(name)) return { name, end, known: true }
  const done = match[2] !== ""
  if (!done && [...names].some((item) => item.startsWith(name))) return
  return { name, end, known: false }
}
