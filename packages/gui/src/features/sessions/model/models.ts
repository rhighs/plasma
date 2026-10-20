import type { HarnessId } from "./session"
import { HARNESSES } from "./session"
import { loadProjectProviderSettings } from "./projectProviders"
import { isServerHarnessReady } from "../../../integrations/harness/providers/supercode/serverHarnessCapabilities"

export type ModelSettingChoice = {
  value: string
  label: string
}

export type ModelSetting = {
  id: string
  label: string
  kind: "select" | "toggle"
  value: string
  options: ModelSettingChoice[]
  description?: string
}

export type AgentModel = {
  id: string
  harness: HarnessId
  name: string
  nativeId?: string
  /** Concrete native id a moving alias (`opus`) currently launches. */
  aliasTarget?: string
  /** Upstream provider inside a multi-provider harness such as OpenCode. */
  provider?: {
    id: string
    name: string
  }
  settings?: ModelSetting[]
  /** Context window, when the harness catalog reports one. */
  contextWindow?: number
}

export const MODELS: AgentModel[] = [
  {
    id: "supercode:default",
    harness: "supercode",
    name: "Server default",
    nativeId: "default",
  },
]

export const DEFAULT_MODEL_ID: Record<HarnessId, string> = {
  supercode: "supercode:default",
  claude: "",
  codex: "",
}

const FAVORITES_KEY = "supercode.favoriteModels"
const MODEL_PICKER_TAB_KEY = "supercode.modelPickerTab"
const HIDDEN_PICKER_PROVIDERS_KEY = "supercode.hiddenPickerProviders"
const LAST_MODEL_KEY = "supercode.lastModel"
const LAST_MODEL_SETTINGS_KEY = "supercode.lastModelSettings"
const DEFAULT_MODELS_KEY = "supercode.defaultModels"
const RECENT_MODELS_KEY = "supercode.recentModels"
const RECENT_MODEL_LIMIT = 6

export type ModelPickerTab = "favorites" | HarnessId

export type LastModelChoice = {
  harness: HarnessId
  model: string
}

const HARNESS_ORDER: HarnessId[] = ["supercode", "claude", "codex"]

const EMPTY_MODELS: AgentModel[] = []

let overlays: Partial<Record<HarnessId, AgentModel[]>> = {}
let overlayDefaults: Partial<Record<HarnessId, string>> = {}
let supercodeCatalogFailure: string | undefined
let catalogVersion = 0
const listeners = new Set<() => void>()

function emit() {
  catalogVersion += 1
  baseByHarness = null
  indexById = null
  allCache = null
  for (const listener of listeners) listener()
}

export function subscribeModels(onStoreChange: () => void): () => void {
  listeners.add(onStoreChange)
  return () => {
    listeners.delete(onStoreChange)
  }
}

export function getModelSnapshot(): number {
  return catalogVersion
}

export function setHarnessModels(harness: HarnessId, models: AgentModel[], effectiveDefault?: string) {
  if (harness === "supercode") supercodeCatalogFailure = undefined
  overlays = { ...overlays, [harness]: models }
  overlayDefaults = {
    ...overlayDefaults,
    [harness]:
      effectiveDefault && models.some((model) => model.id === effectiveDefault)
        ? effectiveDefault
        : pickDefaultId(harness, models),
  }
  emit()
}

export function supercodeCatalogError(): string | undefined {
  return supercodeCatalogFailure
}

export function setSupercodeCatalogError(message: string) {
  supercodeCatalogFailure = message
  emit()
}

/** True after a live CLI catalog has replaced the built-in fallback list. */
export function hasLiveCatalog(harness: HarnessId): boolean {
  return overlays[harness] != null
}

/** Test seam. */
export function resetHarnessModelOverlays() {
  overlays = {}
  overlayDefaults = {}
  supercodeCatalogFailure = undefined
  emit()
}

export function defaultModelId(harness: HarnessId): string {
  return overlayDefaults[harness] ?? DEFAULT_MODEL_ID[harness]
}

// `modelsFor`/`findModel` sit in render bodies (every session card, every
// provider row, the picker itself), so they must not rebuild the catalog on
// each call. These caches are dropped in `emit()` whenever an overlay lands.
let baseByHarness: Partial<Record<HarnessId, AgentModel[]>> | null = null
let allCache: AgentModel[] | null = null
let indexById: Map<string, AgentModel> | null = null

function baseModelsFor(harness: HarnessId): AgentModel[] {
  if (!baseByHarness) {
    const grouped: Partial<Record<HarnessId, AgentModel[]>> = {}
    for (const model of MODELS) {
      ;(grouped[model.harness] ??= []).push(model)
    }
    baseByHarness = grouped
  }
  return baseByHarness[harness] ?? EMPTY_MODELS
}

export function modelsFor(harness: HarnessId): AgentModel[] {
  return overlays[harness] ?? baseModelsFor(harness)
}

export function allModels(): AgentModel[] {
  return (allCache ??= HARNESS_ORDER.flatMap(modelsFor))
}

export function findModel(id: string): AgentModel | undefined {
  if (!indexById) {
    const index = new Map<string, AgentModel>()
    // First writer wins, matching the previous `allModels().find(...)` order.
    for (const model of allModels()) {
      if (!index.has(model.id)) index.set(model.id, model)
    }
    indexById = index
  }
  return indexById.get(id)
}

/** The bundled list never changes, so index it once for `lookupModel`. */
const bundledById = new Map(MODELS.map((model) => [model.id, model]))

/** Live catalog first, bundled list second. The bundled entry keeps the full native id that re-deriving from the key would lose. */
function lookupModel(id: string): AgentModel | undefined {
  return findModel(id) ?? bundledById.get(id)
}

export function resolveModel(harness: HarnessId, id?: string): AgentModel {
  const available = modelsFor(harness)
  const requested = id?.trim()
  if (harness === "supercode" && available.length === 0)
    return {
      id: requested || "supercode:default",
      harness,
      name: "Server model unavailable",
      nativeId: "",
    }
  if (requested) {
    if (harness === "supercode" && requested === "supercode:default") {
      const effectiveDefault = overlayDefaults[harness]
      const model = effectiveDefault ? lookupModel(effectiveDefault) : undefined
      if (model) return model
    }
    const exact = lookupModel(requested)
    if (exact && exact.harness === harness) return exact
    if (harness === "supercode" && requested !== "supercode:default")
      return {
        id: requested,
        harness,
        name: `Unavailable: ${requested.replace(/^supercode:/, "")}`,
        nativeId: "",
      }
    const slug = nativeIdFrom(requested)
    const byNative = available.find((model) => (model.nativeId ?? nativeIdFrom(model.id)) === slug)
    if (byNative) return byNative
    // Persisted sessions remain readable even when the server no longer
    // publishes a model catalog for their harness.
    return { id: requested, harness, name: slug || requested, nativeId: slug }
  }
  if (available.length === 0) {
    return {
      id: "",
      harness,
      name: harness === "supercode" ? "Server default" : "Server-managed model",
      nativeId: "",
    }
  }
  const fallbackId = defaultModelId(harness)
  return (fallbackId ? lookupModel(fallbackId) : undefined) ?? available[0]
}

/** Catalog-reported context window for a model id, when known. */
export function modelContextWindow(id: string): number | undefined {
  const window = findModel(id)?.contextWindow
  return window && window > 0 ? window : undefined
}

export function nativeModelId(model: AgentModel | string): string {
  if (typeof model !== "string") {
    return model.nativeId ?? nativeIdFrom(model.id)
  }
  const found = findModel(model)
  if (found) {
    return found.nativeId ?? nativeIdFrom(found.id)
  }
  return nativeIdFrom(model)
}

export function defaultModelSettings(model: AgentModel): Record<string, string> {
  const settings: Record<string, string> = {}
  for (const setting of model.settings ?? []) {
    settings[setting.id] = setting.value
  }
  return settings
}

export function mergeModelSettings(model: AgentModel, current?: Record<string, string>): Record<string, string> {
  if (modelsFor(model.harness).length === 0) return { ...current }
  const next = defaultModelSettings(model)
  if (!current) return next
  for (const setting of model.settings ?? []) {
    const value = compatibleSettingValue(setting, current[setting.id])
    if (value != null) next[setting.id] = value
  }
  return next
}

const EFFORT_SETTING_IDS = new Set([
  "effort",
  "reasoning",
  "reasoningEffort",
  // Server catalogs use a few synonymous setting ids for reasoning level.
  "thinking",
  "variant",
])

/** True for the select setting ids that control reasoning effort. */
export function isEffortSettingId(id: string): boolean {
  return EFFORT_SETTING_IDS.has(id)
}

/** The select setting that controls reasoning effort for this model, if any. */
export function modelEffortSetting(model: AgentModel): ModelSetting | undefined {
  return model.settings?.find((setting) => setting.kind === "select" && EFFORT_SETTING_IDS.has(setting.id))
}

export function modelEffortLabel(model: AgentModel, values?: Record<string, string>): string | undefined {
  const setting = modelEffortSetting(model)
  if (!setting) return undefined
  const value = values?.[setting.id] ?? setting.value
  return setting.options.find((option) => option.value === value)?.label ?? value
}

/** Last chosen effort/fast/etc., applied to any model that supports those values. */
export function preferredModelSettings(model: AgentModel, current?: Record<string, string>): Record<string, string> {
  if (modelsFor(model.harness).length === 0) return { ...current }
  if (model.harness === "supercode") return mergeModelSettings(model, current)
  return mergeModelSettings(model, {
    ...current,
    ...loadLastModelSettings(),
  })
}

export function loadLastModelSettings(): Record<string, string> {
  try {
    const raw = localStorage.getItem(LAST_MODEL_SETTINGS_KEY)
    if (!raw) return {}
    return parseStringRecord(JSON.parse(raw))
  } catch {
    return {}
  }
}

export function saveLastModelSettings(settings: Record<string, string>, mode: "overwrite" | "fill" = "overwrite") {
  const prev = loadLastModelSettings()
  const incoming = parseStringRecord(settings)
  const next = mode === "fill" ? { ...incoming, ...prev } : { ...prev, ...incoming }
  try {
    localStorage.setItem(LAST_MODEL_SETTINGS_KEY, JSON.stringify(next))
  } catch {
    // private mode / quota
  }
}

/** Compound catalog id with its selected settings. */
export function encodeModelLaunchId(modelId: string, settings?: Record<string, string>): string {
  const model = findModel(modelId)
  const native = nativeModelId(model ?? modelId)
  const defs = model?.settings ?? []
  if (!native || defs.length === 0) return native
  const parts = defs.map((setting) => `${setting.id}=${settings?.[setting.id] ?? setting.value}`)
  return `${native}[${parts.join(",")}]`
}

export function loadFavoriteModels(): string[] {
  try {
    const raw = localStorage.getItem(FAVORITES_KEY)
    if (!raw) return []
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.filter((id): id is string => typeof id === "string")
  } catch {
    return []
  }
}

export function saveFavoriteModels(ids: string[]) {
  try {
    localStorage.setItem(FAVORITES_KEY, JSON.stringify(ids))
  } catch {
    // private mode / quota
  }
}

function isHarnessId(value: string): value is HarnessId {
  return HARNESS_ORDER.includes(value as HarnessId)
}

export function loadModelPickerTab(): ModelPickerTab {
  try {
    const raw = localStorage.getItem(MODEL_PICKER_TAB_KEY)
    if (!raw) return "favorites"
    if (raw === "favorites") return "favorites"
    if (isHarnessId(raw)) return raw
    return "favorites"
  } catch {
    return "favorites"
  }
}

export function saveModelPickerTab(tab: ModelPickerTab) {
  try {
    localStorage.setItem(MODEL_PICKER_TAB_KEY, tab)
  } catch {
    // private mode / quota
  }
}

let pickerVisibilityVersion = 0
const pickerVisibilityListeners = new Set<() => void>()

function emitPickerVisibility() {
  pickerVisibilityVersion += 1
  for (const listener of pickerVisibilityListeners) listener()
}

export function subscribePickerVisibility(onStoreChange: () => void): () => void {
  pickerVisibilityListeners.add(onStoreChange)
  return () => {
    pickerVisibilityListeners.delete(onStoreChange)
  }
}

export function getPickerVisibilitySnapshot(): number {
  return pickerVisibilityVersion
}

export function loadHiddenPickerProviders(): HarnessId[] {
  try {
    const raw = localStorage.getItem(HIDDEN_PICKER_PROVIDERS_KEY)
    if (!raw) return []
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.filter((id): id is HarnessId => typeof id === "string" && isHarnessId(id))
  } catch {
    return []
  }
}

export function isPickerProviderVisible(id: HarnessId): boolean {
  return !loadHiddenPickerProviders().includes(id)
}

export function savePickerProviderVisible(id: HarnessId, visible: boolean) {
  const hidden = new Set(loadHiddenPickerProviders())
  if (visible) hidden.delete(id)
  else hidden.add(id)
  try {
    localStorage.setItem(HIDDEN_PICKER_PROVIDERS_KEY, JSON.stringify([...hidden]))
  } catch {
    // private mode / quota
  }
  emitPickerVisibility()
}

/** Server-ready providers the user has not hidden appear as picker tabs. */
export function showProviderInModelPicker(id: HarnessId, available: boolean, known: boolean): boolean {
  if (!isPickerProviderVisible(id)) return false
  return !known || available
}

export function modelPickerTabs(available: (id: HarnessId) => boolean): ModelPickerTab[] {
  return ["favorites", ...HARNESSES.filter(available)]
}

export function coerceModelPickerTab(tab: ModelPickerTab, available: (id: HarnessId) => boolean): ModelPickerTab {
  const tabs = modelPickerTabs(available)
  return tabs.includes(tab) ? tab : "favorites"
}

export function stepModelPickerTab(
  tab: ModelPickerTab,
  delta: -1 | 1,
  available: (id: HarnessId) => boolean,
): ModelPickerTab {
  const tabs = modelPickerTabs(available)
  if (tabs.length === 0) return tab
  const index = tabs.indexOf(tab)
  const from = index < 0 ? 0 : index
  return tabs[(from + delta + tabs.length) % tabs.length] ?? tab
}

export function loadDefaultModels(): Partial<Record<HarnessId, string>> {
  try {
    const raw = localStorage.getItem(DEFAULT_MODELS_KEY)
    if (!raw) return {}
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return {}
    }
    const out: Partial<Record<HarnessId, string>> = {}
    for (const [key, value] of Object.entries(parsed)) {
      if (isHarnessId(key) && typeof value === "string" && value) {
        out[key] = value
      }
    }
    return out
  } catch {
    return {}
  }
}

export function saveDefaultModel(harness: HarnessId, model: string) {
  const next = { ...loadDefaultModels(), [harness]: model }
  try {
    localStorage.setItem(DEFAULT_MODELS_KEY, JSON.stringify(next))
  } catch {
    // private mode / quota
  }
}

/** User-picked model for a provider, else the catalog default. */
export function preferredModelId(harness: HarnessId): string {
  if (harness === "supercode") return defaultModelId(harness)
  const saved = loadDefaultModels()[harness]
  if (saved) return saved
  const last = loadLastModelChoice()
  if (last?.harness === harness) return last.model
  return defaultModelId(harness)
}

/**
 * `preferred` unless the project hides it, in which case the first provider the
 * project still allows. Falls back to `preferred` when a project has hidden
 * everything, so a conversation always has a provider.
 */
export function firstEnabledHarness(cwd: string | undefined, preferred: HarnessId): HarnessId {
  const hidden = new Set(loadProjectProviderSettings(cwd).hidden ?? [])
  const enabled = (id: HarnessId) => !hidden.has(id) && (id === "supercode" || isServerHarnessReady(id, cwd))
  if (enabled(preferred)) return preferred
  return HARNESSES.find(enabled) ?? "supercode"
}

/** Provider + model new conversations should start with. */
export function defaultSessionChoice(cwd?: string): LastModelChoice {
  const project = loadProjectProviderSettings(cwd)
  const last = loadLastModelChoice()
  const harness = firstEnabledHarness(cwd, project.defaultHarness ?? last?.harness ?? "supercode")
  const model =
    project.models?.[harness] ??
    (project.defaultHarness === harness ? project.defaultModel : undefined) ??
    preferredModelId(harness)
  return { harness, model }
}

export function loadLastModelChoice(): LastModelChoice | null {
  try {
    const raw = localStorage.getItem(LAST_MODEL_KEY)
    if (!raw) return null
    const parsed: unknown = JSON.parse(raw)
    if (
      typeof parsed === "object" &&
      parsed != null &&
      "harness" in parsed &&
      "model" in parsed &&
      typeof (parsed as LastModelChoice).harness === "string" &&
      typeof (parsed as LastModelChoice).model === "string" &&
      isHarnessId((parsed as LastModelChoice).harness)
    ) {
      return parsed as LastModelChoice
    }
    return null
  } catch {
    return null
  }
}

export function saveLastModelChoice(harness: HarnessId, model: string) {
  saveDefaultModel(harness, model)
  try {
    localStorage.setItem(LAST_MODEL_KEY, JSON.stringify({ harness, model }))
  } catch {
    // private mode / quota
  }
}

export function loadRecentModelChoices(): LastModelChoice[] {
  try {
    const raw = localStorage.getItem(RECENT_MODELS_KEY)
    if (!raw) return []
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    const seen = new Set<string>()
    const choices: LastModelChoice[] = []
    for (const item of parsed) {
      if (
        typeof item !== "object" ||
        item == null ||
        !("harness" in item) ||
        !("model" in item) ||
        typeof (item as LastModelChoice).harness !== "string" ||
        typeof (item as LastModelChoice).model !== "string" ||
        !isHarnessId((item as LastModelChoice).harness)
      ) {
        continue
      }
      const choice = item as LastModelChoice
      const key = `${choice.harness}\0${choice.model}`
      if (seen.has(key)) continue
      seen.add(key)
      choices.push(choice)
      if (choices.length === RECENT_MODEL_LIMIT) break
    }
    return choices
  } catch {
    return []
  }
}

export function saveRecentModelChoice(harness: HarnessId, model: string): LastModelChoice[] {
  const next = [
    { harness, model },
    ...loadRecentModelChoices().filter((choice) => choice.harness !== harness || choice.model !== model),
  ].slice(0, RECENT_MODEL_LIMIT)
  try {
    localStorage.setItem(RECENT_MODELS_KEY, JSON.stringify(next))
  } catch {
    // private mode / quota
  }
  return next
}

function parseStringRecord(value: unknown): Record<string, string> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {}
  const out: Record<string, string> = {}
  for (const [key, entry] of Object.entries(value)) {
    if (typeof entry === "string") out[key] = entry
  }
  return out
}

/** Server catalogs may use `extra-high` or `xhigh` for the same effort level. */
const SETTING_VALUE_ALIASES: Record<string, string> = {
  "extra-high": "xhigh",
  xhigh: "extra-high",
}

function compatibleSettingValue(setting: ModelSetting, value: string | undefined): string | undefined {
  if (value == null) return undefined
  if (setting.options.some((option) => option.value === value)) return value
  const alias = SETTING_VALUE_ALIASES[value]
  if (alias && setting.options.some((option) => option.value === alias)) return alias
  return undefined
}

function nativeIdFrom(id: string): string {
  const trimmed = id.trim()
  const colon = trimmed.indexOf(":")
  const slug = colon >= 0 ? trimmed.slice(colon + 1) : trimmed
  const bracket = slug.indexOf("[")
  return bracket >= 0 ? slug.slice(0, bracket) : slug
}

function pickDefaultId(harness: HarnessId, models: AgentModel[]): string {
  return (
    models.find((model) => model.id === DEFAULT_MODEL_ID[harness])?.id ?? models[0]?.id ?? DEFAULT_MODEL_ID[harness]
  )
}
