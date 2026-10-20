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
const TYPO_PENALTY = 60
const MIN_TYPO_LEN = 4

const within1 = (a: string, b: string) => {
  if (a === b) return true
  if (Math.abs(a.length - b.length) > 1) return false
  let i = 0
  while (i < a.length && i < b.length && a[i] === b[i]) i++
  if (a.length === b.length) {
    if (a.slice(i + 1) === b.slice(i + 1)) return true
    return a[i] === b[i + 1] && a[i + 1] === b[i] && a.slice(i + 2) === b.slice(i + 2)
  }
  const [long, short] = a.length > b.length ? [a, b] : [b, a]
  return long.slice(i + 1) === short.slice(i)
}

const typoMatch = (needle: string, text: string) => {
  const words = text
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean)
  return needle
    .toLowerCase()
    .split(/\s+/)
    .every((t) => t.length >= MIN_TYPO_LEN && words.some((w) => within1(t, w)))
}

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
      if (hit) return [{ ...c, ...hit }]
      return typoMatch(needle, c.label) ? [{ ...c, score: -TYPO_PENALTY, positions: [] }] : []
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
    const typo = !label && !inExtra && typoMatch(needle, `${e.label} ${e.extra}`)
    const hit =
      label ??
      (inExtra ? { score: -KEYWORD_PENALTY, positions: [] } : typo ? { score: -TYPO_PENALTY, positions: [] } : null)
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
