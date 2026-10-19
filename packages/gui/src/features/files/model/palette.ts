import { fuzzyMatch, type FuzzyHit } from "../../../shared/lib/fuzzy"
import {
  SETTINGS_INDEX,
  SETTINGS_SECTIONS,
  settingsSectionLabel,
  type SettingsSectionId,
} from "../../settings/model/settings"

export type PaletteCommand = {
  id: string
  label: string
  hint?: string
}

export type PaletteItem = FuzzyHit & {
  key: string
  kind: "command" | "setting"
  label: string
  hint?: string
  scope?: string
  command?: string
  section?: SettingsSectionId
  settingId?: string | null
}

const KEYWORD_PENALTY = 40

export function rankPalette(query: string, commands: PaletteCommand[], limit = 50): PaletteItem[] {
  const needle = query.trim()
  const cmds = commands.map(
    (c): PaletteItem => ({
      key: `command:${c.id}`,
      kind: "command",
      label: c.label,
      hint: c.hint,
      command: c.id,
      score: 0,
      positions: [],
    }),
  )
  if (!needle) return cmds

  const hits = [
    ...cmds.flatMap((c) => {
      const hit = fuzzyMatch(needle, c.label)
      return hit ? [{ ...c, ...hit }] : []
    }),
    ...settingItems(needle),
  ]
  return hits.sort((a, b) => b.score - a.score || a.label.localeCompare(b.label)).slice(0, limit)
}

function settingItems(needle: string): PaletteItem[] {
  const entries = SETTINGS_INDEX.map((e) => ({
    key: `setting:${e.id}`,
    section: e.section,
    settingId: e.id,
    label: e.label,
    extra: e.keywords ?? "",
  }))
  const sections = SETTINGS_SECTIONS.map((s) => ({
    key: `section:${s.id}`,
    section: s.id,
    settingId: null,
    label: s.label,
    extra: `${s.description} ${s.keywords ?? ""}`,
  }))
  return [...entries, ...sections].flatMap((e): PaletteItem[] => {
    const label = fuzzyMatch(needle, e.label)
    const words = e.extra.toLowerCase()
    const inExtra =
      !label &&
      needle
        .toLowerCase()
        .split(/\s+/)
        .every((t) => words.includes(t))
    const hit = label ?? (inExtra ? { score: -KEYWORD_PENALTY, positions: [] } : null)
    if (!hit) return []
    return [
      {
        key: e.key,
        kind: "setting",
        label: e.label,
        scope: settingsSectionLabel(e.section),
        section: e.section,
        settingId: e.settingId,
        score: hit.score - (e.settingId ? 0 : 1),
        positions: hit.positions,
      },
    ]
  })
}
