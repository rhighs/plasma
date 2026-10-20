export * as Extension from "./extension.js"

import { createHash } from "node:crypto"
import { cp, lstat, mkdir, readdir, readFile, readlink, rename, rm, writeFile } from "node:fs/promises"
import path from "node:path"
import { Option, Schema } from "effect"

export const manifestFile = "supercode-extension.json"
export const permissions = ["fs.read", "fs.write", "network", "shell", "session"] as const

export type Permission = (typeof permissions)[number]
export type Code =
  | "manifest"
  | "incompatible"
  | "exists"
  | "unknown"
  | "not-newer"
  | "pinned"
  | "ungranted"
  | "no-previous"
  | "corrupt"
  | "denied"
  | "index"

export class Failure extends Error {
  constructor(
    readonly code: Code,
    msg: string,
  ) {
    super(msg)
  }
}

const Version = Schema.String.check(Schema.isPattern(/^\d+\.\d+\.\d+$/))
const Id = Schema.String.check(Schema.isPattern(/^[a-z0-9][a-z0-9-]*\.[a-z0-9][a-z0-9-]*$/))

const Rel = Schema.String.check(
  Schema.makeFilter((val) =>
    path.isAbsolute(val) || val.split(/[\\/]/).includes("..") ? "path must stay inside the extension" : undefined,
  ),
)

export const Manifest = Schema.Struct({
  id: Id,
  name: Schema.String,
  version: Version,
  description: Schema.optional(Schema.String),
  minHost: Schema.optional(Version),
  main: Schema.optional(Rel),
  permissions: Schema.Array(Schema.Literals(permissions)),
  contributes: Schema.optional(
    Schema.Struct({
      commands: Schema.optional(Schema.Array(Schema.Struct({ id: Schema.String, title: Schema.String }))),
      themes: Schema.optional(Schema.Array(Schema.Struct({ id: Schema.String, path: Rel }))),
    }),
  ),
})
export type Manifest = typeof Manifest.Type

const Rec = Schema.Struct({
  active: Version,
  previous: Schema.optional(Version),
  enabled: Schema.Boolean,
  pinned: Schema.Boolean,
  grants: Schema.Array(Schema.Literals(permissions)),
})
const State = Schema.Struct({ extensions: Schema.Record(Schema.String, Rec) })
type State = typeof State.Type

export type Status = "active" | "disabled" | "needs-grant" | "corrupt" | "incompatible"

export interface Entry {
  readonly manifest: Manifest
  readonly status: Status
  readonly enabled: boolean
  readonly pinned: boolean
  readonly grants: readonly Permission[]
  readonly previous?: string
  readonly dir: string
}

export async function readManifest(src: string): Promise<Manifest> {
  const raw = await readFile(path.join(src, manifestFile), "utf8").catch(() => undefined)
  if (raw === undefined) throw new Failure("manifest", `${manifestFile} not found in ${src}`)
  const val = await Promise.resolve()
    .then(() => JSON.parse(raw) as unknown)
    .catch(() => undefined)
  const man = Schema.decodeUnknownOption(Manifest)(val)
  if (Option.isNone(man)) throw new Failure("manifest", `invalid ${manifestFile} in ${src}`)
  return man.value
}

export async function install(root: string, src: string, host: string) {
  const man = await readManifest(src)
  if ((await readState(root)).extensions[man.id]) throw new Failure("exists", `${man.id} is already installed`)
  assertCompatible(man, host)
  await stage(root, src, man)
  await mutate(root, (st) => ({
    extensions: { ...st.extensions, [man.id]: { active: man.version, enabled: false, pinned: false, grants: [] } },
  }))
  return man
}

export async function update(root: string, src: string, host: string) {
  const man = await readManifest(src)
  const rec = (await readState(root)).extensions[man.id]
  if (!rec) throw new Failure("unknown", `${man.id} is not installed`)
  if (rec.pinned) throw new Failure("pinned", `${man.id} is pinned to ${rec.active}`)
  if (compare(man.version, rec.active) <= 0)
    throw new Failure("not-newer", `${man.version} is not newer than ${rec.active}`)
  assertCompatible(man, host)
  await stage(root, src, man)
  await mutate(root, (st) => ({
    extensions: {
      ...st.extensions,
      [man.id]: {
        ...rec,
        active: man.version,
        previous: rec.active,
        grants: rec.grants.filter((p) => man.permissions.includes(p)),
      },
    },
  }))
  return man
}

export async function rollback(root: string, id: string) {
  const rec = await need(root, id)
  const prev = rec.previous
  if (!prev) throw new Failure("no-previous", `${id} has no previous version`)
  const man = await readManifest(versionDir(root, id, prev))
  await mutate(root, (st) => ({
    extensions: {
      ...st.extensions,
      [id]: {
        ...rec,
        active: prev,
        previous: undefined,
        grants: rec.grants.filter((p) => man.permissions.includes(p)),
      },
    },
  }))
}

export async function grant(root: string, id: string, perms: readonly Permission[]) {
  const rec = await need(root, id)
  const man = await readManifest(versionDir(root, id, rec.active))
  const extra = perms.filter((p) => !man.permissions.includes(p))
  if (extra.length) throw new Failure("ungranted", `${id} does not request ${extra.join(", ")}`)
  await patch(root, id, { grants: [...new Set([...rec.grants, ...perms])] })
}

export async function revoke(root: string, id: string, perms: readonly Permission[]) {
  const rec = await need(root, id)
  await patch(root, id, { grants: rec.grants.filter((p) => !perms.includes(p)) })
}

export async function setEnabled(root: string, id: string, enabled: boolean) {
  await need(root, id)
  await patch(root, id, { enabled })
}

export async function setPinned(root: string, id: string, pinned: boolean) {
  await need(root, id)
  await patch(root, id, { pinned })
}

export async function uninstall(root: string, id: string) {
  await need(root, id)
  await mutate(root, (st) => ({
    extensions: Object.fromEntries(Object.entries(st.extensions).filter(([k]) => k !== id)),
  }))
  await rm(path.join(root, "packages", id), { recursive: true, force: true })
}

export async function list(root: string, host: string): Promise<Entry[]> {
  const st = await readState(root)
  return Promise.all(
    Object.entries(st.extensions).map(async ([id, rec]): Promise<Entry> => {
      const dir = versionDir(root, id, rec.active)
      const base = { enabled: rec.enabled, pinned: rec.pinned, grants: rec.grants, previous: rec.previous, dir }
      const man = await readManifest(dir).catch(() => undefined)
      const stored = await readFile(path.join(dir, ".digest"), "utf8").catch(() => undefined)
      if (!man || stored === undefined || stored !== (await digest(dir)))
        return { ...base, status: "corrupt", manifest: man ?? { id, name: id, version: rec.active, permissions: [] } }
      if (compare(man.minHost ?? "0.0.0", host) > 0) return { ...base, status: "incompatible", manifest: man }
      if (!rec.enabled) return { ...base, status: "disabled", manifest: man }
      if (man.permissions.some((p) => !rec.grants.includes(p))) return { ...base, status: "needs-grant", manifest: man }
      return { ...base, status: "active", manifest: man }
    }),
  )
}

export async function active(root: string, host: string) {
  return (await list(root, host)).filter((e) => e.status === "active")
}

export type ContributedTheme =
  | { readonly extension: string; readonly id: string; readonly value: unknown }
  | { readonly extension: string; readonly id: string; readonly error: string }

export async function themes(root: string, host: string): Promise<ContributedTheme[]> {
  const entries = (await list(root, host)).filter((e) => e.status === "active" || e.status === "needs-grant")
  return Promise.all(
    entries.flatMap((e) =>
      (e.manifest.contributes?.themes ?? []).map(async (theme): Promise<ContributedTheme> => {
        const base = { extension: e.manifest.id, id: theme.id }
        const file = path.resolve(e.dir, theme.path)
        if (path.relative(e.dir, file).startsWith("..") || path.isAbsolute(path.relative(e.dir, file)))
          return { ...base, error: `${theme.path} is outside the extension` }
        const raw = await readFile(file, "utf8").catch(() => undefined)
        if (raw === undefined) return { ...base, error: `${theme.path} could not be read` }
        return Promise.resolve()
          .then((): ContributedTheme => ({ ...base, value: JSON.parse(raw) as unknown }))
          .catch((): ContributedTheme => ({ ...base, error: `${theme.path} is not valid JSON` }))
      }),
    ),
  )
}

export async function search(root: string, host: string, query: string) {
  const q = query.trim().toLowerCase()
  return (await list(root, host)).filter((e) =>
    [e.manifest.id, e.manifest.name, e.manifest.description ?? ""].some((s) => s.toLowerCase().includes(q)),
  )
}

export async function authorize(root: string, host: string, id: string, perm: Permission) {
  const entry = (await list(root, host)).find((e) => e.manifest.id === id)
  if (!entry) throw new Failure("unknown", `${id} is not installed`)
  if (entry.status !== "active") throw new Failure("denied", `${id} is ${entry.status}`)
  if (!entry.grants.includes(perm)) throw new Failure("denied", `${id} was not granted ${perm}`)
  return entry
}

const Index = Schema.Struct({ extensions: Schema.Array(Schema.Struct({ id: Id, path: Schema.String })) })

export async function readIndex(file: string) {
  const raw = await readFile(file, "utf8").catch(() => undefined)
  if (raw === undefined) throw new Failure("index", `index ${file} not found`)
  const val = await Promise.resolve()
    .then(() => JSON.parse(raw) as unknown)
    .catch(() => undefined)
  const idx = Schema.decodeUnknownOption(Index)(val)
  if (Option.isNone(idx)) throw new Failure("index", `invalid index ${file}`)
  return Promise.all(
    idx.value.extensions.map(async (e) => {
      const dir = path.join(path.dirname(file), e.path)
      const manifest = await readManifest(dir)
      if (manifest.id !== e.id) throw new Failure("index", `index lists ${e.id} but ${dir} contains ${manifest.id}`)
      return { dir, manifest }
    }),
  )
}

export async function resolveSource(src: string, index?: string) {
  if (!index) return path.resolve(src)
  const found = (await readIndex(index)).find((e) => e.manifest.id === src)
  if (!found) throw new Failure("unknown", `${src} is not listed in ${index}`)
  return found.dir
}

export async function discover(dir: string) {
  const names = await readdir(dir).catch(() => [] as string[])
  const found = await Promise.all(
    names.sort().map((name) =>
      readManifest(path.join(dir, name)).then(
        (manifest) => ({ dir: path.join(dir, name), manifest }),
        () => undefined,
      ),
    ),
  )
  return found.filter((x) => x !== undefined)
}

function assertCompatible(man: Manifest, host: string) {
  if (compare(man.minHost ?? "0.0.0", host) > 0)
    throw new Failure("incompatible", `${man.id} requires host ${man.minHost}, running ${host}`)
}

function compare(a: string, b: string) {
  const x = a.split(".").map(Number)
  const y = b.split(".").map(Number)
  return x.map((n, i) => n - y[i]!).find((d) => d !== 0) ?? 0
}

function versionDir(root: string, id: string, version: string) {
  return path.join(root, "packages", id, version)
}

async function stage(root: string, src: string, man: Manifest) {
  const dst = versionDir(root, man.id, man.version)
  await rm(dst, { recursive: true, force: true })
  await mkdir(path.dirname(dst), { recursive: true })
  await cp(src, dst, { recursive: true, dereference: true, filter: (f) => path.basename(f) !== ".digest" })
  await writeFile(path.join(dst, ".digest"), await digest(dst))
}

async function digest(dir: string): Promise<string> {
  const hash = createHash("sha256")
  for (const f of (await collect(dir, "")).sort())
    hash
      .update(f)
      .update("\0")
      .update(await content(path.join(dir, f)))
      .update("\0")
  return hash.digest("hex")
}

async function content(file: string) {
  if ((await lstat(file)).isSymbolicLink()) return `link:${await readlink(file)}`
  return readFile(file)
}

async function collect(dir: string, rel: string): Promise<string[]> {
  const entries = await readdir(path.join(dir, rel), { withFileTypes: true })
  const nested = await Promise.all(
    entries.map((e) => {
      const p = path.join(rel, e.name)
      if (e.isDirectory()) return collect(dir, p)
      return p !== ".digest" ? [p] : []
    }),
  )
  return nested.flat()
}

async function readState(root: string): Promise<State> {
  const raw = await readFile(path.join(root, "state.json"), "utf8").catch(() => undefined)
  if (raw === undefined) return { extensions: {} }
  const st = Schema.decodeUnknownOption(State)(JSON.parse(raw))
  if (Option.isNone(st)) throw new Failure("corrupt", "extension state is unreadable")
  return st.value
}

async function mutate(root: string, fn: (st: State) => State) {
  const next = fn(await readState(root))
  await mkdir(root, { recursive: true })
  const tmp = path.join(root, `state.json.${process.pid}.tmp`)
  await writeFile(tmp, JSON.stringify(next, null, 2))
  await rename(tmp, path.join(root, "state.json"))
}

async function patch(root: string, id: string, val: Partial<typeof Rec.Type>) {
  await mutate(root, (st) => ({ extensions: { ...st.extensions, [id]: { ...st.extensions[id]!, ...val } } }))
}

async function need(root: string, id: string) {
  const rec = (await readState(root)).extensions[id]
  if (!rec) throw new Failure("unknown", `${id} is not installed`)
  return rec
}
