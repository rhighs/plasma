import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import { Document, parseDocument } from "yaml"

type Kind = "number" | "bool" | "string"

export const GUI_CONFIG_FIELDS: readonly { path: string; key: string; kind: Kind }[] = [
  { path: "appearance.ui_scale", key: "supercode.uiScale", kind: "number" },
  { path: "appearance.color_scheme", key: "supercode.colorScheme", kind: "string" },
  { path: "appearance.accent_color", key: "supercode.accentColor", kind: "string" },
  { path: "appearance.theme_hue", key: "supercode.themeHue", kind: "number" },
  { path: "appearance.theme_saturation", key: "supercode.themeSaturation", kind: "number" },
  { path: "appearance.theme_dark_lightness", key: "supercode.themeDarkLightness", kind: "number" },
  { path: "appearance.sidebar_opacity", key: "supercode.sidebarOpacity", kind: "number" },
  { path: "appearance.sidebar_blur", key: "supercode.sidebarBlur", kind: "number" },
  { path: "display.show_remaining_usage", key: "supercode.showRemainingUsage", kind: "bool" },
  { path: "display.mask_emails", key: "supercode.maskEmails", kind: "bool" },
  { path: "display.composer_autocorrect", key: "supercode.composerAutocorrect", kind: "bool" },
]

type Store = Pick<Storage, "getItem" | "setItem">

function encode(val: unknown, kind: Kind) {
  if (kind === "bool") return typeof val === "boolean" ? (val ? "1" : "0") : null
  if (kind === "number") return typeof val === "number" && Number.isFinite(val) ? String(val) : null
  return typeof val === "string" ? val : null
}

function decode(raw: string, kind: Kind) {
  if (kind === "bool") return raw === "1" || raw === "true"
  if (kind === "number") return Number.isFinite(Number(raw)) ? Number(raw) : null
  return raw
}

export function syncGuiConfig(text: string | null, store: Store) {
  const doc = text == null ? new Document({}) : parseDocument(text)
  if (doc.errors.length > 0) return { changed: false, text: null }
  const out = GUI_CONFIG_FIELDS.reduce(
    (acc, f) => {
      const path = f.path.split(".")
      const val = encode(doc.getIn(path), f.kind)
      if (val != null) {
        if (store.getItem(f.key) === val) return acc
        store.setItem(f.key, val)
        return { ...acc, changed: true }
      }
      const raw = store.getItem(f.key)
      const seed = raw == null ? null : decode(raw, f.kind)
      if (seed == null) return acc
      doc.setIn(path, seed)
      return { ...acc, seeded: true }
    },
    { changed: false, seeded: false },
  )
  return { changed: out.changed, text: out.seeded ? doc.toString() : null }
}

export async function loadGuiConfig() {
  try {
    const res = syncGuiConfig(await invoke<string | null>("gui_config_read"), localStorage)
    if (res.text != null) await invoke("gui_config_write", { text: res.text })
  } catch {}
}

export function watchGuiConfig() {
  const keys = new Map(GUI_CONFIG_FIELDS.map((f) => [f.key, f]))
  const orig = Storage.prototype.setItem
  let timer: ReturnType<typeof setTimeout> | undefined
  const flush = async () => {
    try {
      const doc = parseDocument((await invoke<string | null>("gui_config_read")) ?? "")
      if (doc.errors.length > 0) return
      GUI_CONFIG_FIELDS.forEach((f) => {
        const raw = localStorage.getItem(f.key)
        const val = raw == null ? null : decode(raw, f.kind)
        if (val != null) doc.setIn(f.path.split("."), val)
      })
      await invoke("gui_config_write", { text: doc.toString() })
    } catch {}
  }
  Storage.prototype.setItem = function (key: string, val: string) {
    orig.call(this, key, val)
    if (this !== localStorage || !keys.has(key)) return
    clearTimeout(timer)
    timer = setTimeout(flush, 300)
  }
  void listen("gui-config-changed", async () => {
    try {
      const res = syncGuiConfig(await invoke<string | null>("gui_config_read"), localStorage)
      if (res.changed) location.reload()
    } catch {}
  })
}
