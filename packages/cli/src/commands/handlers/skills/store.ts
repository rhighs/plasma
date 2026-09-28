import { createHash } from "node:crypto"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { Option, Schema } from "effect"

export type Source =
  | { readonly type: "local"; readonly path: string }
  | {
      readonly type: "github" | "git"
      readonly url: string
      readonly source: string
      readonly ref?: string
      readonly subpath?: string
      readonly skill?: string
    }

export type Found = { readonly name: string; readonly description: string; readonly dir: string }

export type InstallOptions = {
  readonly input: string
  readonly global: boolean
  readonly skills: readonly string[]
  readonly yes: boolean
  readonly force: boolean
  readonly home: string
  readonly cwd: string
  readonly state?: string
  readonly select?: (found: readonly Found[]) => Promise<readonly Found[]>
}

export type Scope = { readonly global: boolean; readonly home: string; readonly cwd: string; readonly state?: string }

const SKIP = new Set(["node_modules", ".git", "dist", "build", "__pycache__"])
const EXCLUDE_FILES = new Set(["metadata.json"])
const EXCLUDE_DIRS = new Set([".git", "__pycache__", "__pypackages__"])
const CONTAINER_DEPTH = 3
// Mirrors AGENT_PROJECT_SKILL_DIRS in vercel-labs/skills src/skills.ts.
const AGENT_DIRS = [
  ".agents/skills",
  ".claude/skills",
  ".cline/skills",
  ".codebuddy/skills",
  ".codex/skills",
  ".commandcode/skills",
  ".continue/skills",
  ".factory/skills",
  ".github/skills",
  ".goose/skills",
  ".grok/skills",
  ".iflow/skills",
  ".junie/skills",
  ".kilo/skills",
  ".kilocode/skills",
  ".kimchi/skills",
  ".kiro/skills",
  ".minimax/skills",
  ".mux/skills",
  ".neovate/skills",
  ".opencode/skills",
  ".openhands/skills",
  ".pi/skills",
  ".posit/assistant/skills",
  ".qoder/skills",
  ".roo/skills",
  ".trae/skills",
  ".windsurf/skills",
  ".zcode/skills",
  ".zencoder/skills",
]

export function parseSource(input: string, home: string, cwd: string): Source {
  if (input === "~" || input.startsWith("~/")) return { type: "local", path: path.join(home, input.slice(1)) }
  if (path.isAbsolute(input) || input === "." || input === ".." || input.startsWith("./") || input.startsWith("../"))
    return { type: "local", path: path.resolve(cwd, input) }
  const hash = input.indexOf("#")
  const base = hash === -1 ? input : input.slice(0, hash)
  const fragment = hash === -1 ? "" : input.slice(hash + 1)
  const at = fragment.indexOf("@")
  const ref = (at === -1 ? fragment : fragment.slice(0, at)) || undefined
  const skill = at === -1 ? undefined : fragment.slice(at + 1) || undefined
  const extra = { ...(ref ? { ref } : {}), ...(skill ? { skill } : {}) }
  const tree = base.match(/^https?:\/\/github\.com\/([^/]+)\/([^/]+?)(?:\.git)?(?:\/tree\/([^/]+)(?:\/(.+?))?)?\/?$/)
  if (tree) return github(tree[1], tree[2], { ...extra, ...(tree[3] && !ref ? { ref: tree[3] } : {}) }, tree[4])
  if (/^(git@|ssh:\/\/|file:\/\/)/.test(base) || /^https?:\/\/.+\.git\/?$/.test(base))
    return { type: "git", url: base, source: base, ...extra }
  const short = base.replace(/^github:/, "")
  const named = short.match(/^([^/:@]+)\/([^/:@]+)@(.+)$/)
  if (named) return github(named[1], named[2], { ...extra, skill: skill ?? named[3] })
  const plain = short.match(/^([^/:@]+)\/([^/:@]+?)(?:\/(.+?))?\/?$/)
  if (plain) return github(plain[1], plain[2], extra, plain[3])
  throw new Error(`Unsupported skill source: ${input}. Use owner/repo, a git URL or a local path.`)
}

function github(owner: string, repo: string, extra: { ref?: string; skill?: string }, subpath?: string): Source {
  if (subpath && !inside("/r", path.join("/r", subpath))) throw new Error(`Invalid subpath: ${subpath}`)
  return {
    type: "github",
    url: `https://github.com/${owner}/${repo.replace(/\.git$/, "")}.git`,
    source: `${owner}/${repo.replace(/\.git$/, "")}`,
    ...extra,
    ...(subpath ? { subpath } : {}),
  }
}

export async function discover(base: string, subpath?: string, internal = false): Promise<Found[]> {
  if (subpath && !inside(base, path.join(base, subpath))) throw new Error(`Invalid subpath: ${subpath}`)
  const search = subpath ? path.join(base, subpath) : base
  const found: Found[] = []
  const seen = new Set<string>()
  const add = async (dir: string) => {
    const item = await read(dir, internal)
    if (item === false) return false
    if (item && !seen.has(item.name)) {
      seen.add(item.name)
      found.push(item)
    }
    return true
  }
  if (await add(search)) return found
  const walk = async (dir: string, max: number, depth = 1): Promise<void> => {
    const entries = (await fs.readdir(dir, { withFileTypes: true }).catch(() => [])).toSorted((a, b) =>
      a.name.localeCompare(b.name),
    )
    for (const entry of entries) {
      if (!entry.isDirectory()) continue
      const child = path.join(dir, entry.name)
      if ((await add(child)) || depth >= max || SKIP.has(entry.name)) continue
      await walk(child, max, depth + 1)
    }
  }
  await walk(search, 1)
  for (const dir of ["skills", "skills/.curated", "skills/.experimental", "skills/.system", ...AGENT_DIRS])
    await walk(path.join(search, dir), CONTAINER_DEPTH)
  for (const dir of await manifests(search)) await walk(dir, 1)
  if (found.length) return found
  const deep = async (dir: string, depth: number): Promise<void> => {
    if (depth > 5) return
    await add(dir)
    const entries = (await fs.readdir(dir, { withFileTypes: true }).catch(() => [])).toSorted((a, b) =>
      a.name.localeCompare(b.name),
    )
    for (const entry of entries)
      if (entry.isDirectory() && !SKIP.has(entry.name)) await deep(path.join(dir, entry.name), depth + 1)
  }
  await deep(search, 0)
  return found
}

async function read(dir: string, internal: boolean): Promise<Found | undefined | false> {
  const text = await Bun.file(path.join(dir, "SKILL.md"))
    .text()
    .catch(() => undefined)
  if (text === undefined) return false
  const match = text.match(/^---\r?\n([\s\S]*?)\r?\n---/)
  const data = parseYaml(match?.[1] ?? "")
  if (!data || typeof data.name !== "string" || typeof data.description !== "string") {
    process.stderr.write(`Skipped ${path.join(dir, "SKILL.md")}: frontmatter needs string name and description\n`)
    return
  }
  const meta = data.metadata
  const hidden = typeof meta === "object" && meta !== null && "internal" in meta && meta.internal === true
  if (hidden && !internal && !["1", "true"].includes(process.env.INSTALL_INTERNAL_SKILLS ?? "")) return
  return { name: data.name, description: data.description, dir }
}

function parseYaml(text: string): Record<string, unknown> | undefined {
  const parsed: unknown = (() => {
    try {
      return Bun.YAML.parse(text)
    } catch {
      return undefined
    }
  })()
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return
  return Object.fromEntries(Object.entries(parsed))
}

async function manifests(base: string) {
  const text = (file: string) =>
    Bun.file(path.join(base, ".claude-plugin", file))
      .text()
      .catch(() => undefined)
  const dirs: string[] = []
  const plugin = (root: string, skills: readonly string[] = []) => {
    if (!inside(base, root)) return
    for (const item of skills)
      if (item.startsWith("./") && inside(base, path.dirname(path.join(root, item))))
        dirs.push(path.dirname(path.join(root, item)))
    dirs.push(path.join(root, "skills"))
  }
  const market = Option.getOrUndefined(decodeMarket(await text("marketplace.json")))
  const pluginRoot = market?.metadata?.pluginRoot ?? ""
  if (!pluginRoot || pluginRoot.startsWith("./"))
    for (const item of market?.plugins ?? []) {
      if (item.source !== undefined && (typeof item.source !== "string" || !item.source.startsWith("./"))) continue
      plugin(path.join(base, pluginRoot, item.source ?? ""), item.skills)
    }
  const single = Option.getOrUndefined(decodePlugin(await text("plugin.json")))
  if (single) plugin(base, single.skills)
  return dirs
}

const Paths = Schema.optional(Schema.Array(Schema.String))
const decodeMarket = Schema.decodeUnknownOption(
  Schema.fromJsonString(
    Schema.Struct({
      metadata: Schema.optional(Schema.Struct({ pluginRoot: Schema.optional(Schema.String) })),
      plugins: Schema.optional(Schema.Array(Schema.Struct({ source: Schema.optional(Schema.Unknown), skills: Paths }))),
    }),
  ),
)
const decodeEntry = Schema.decodeUnknownOption(
  Schema.Struct({ skills: Schema.Record(Schema.String, Schema.Struct({ source: Schema.String })) }),
)
const decodePlugin = Schema.decodeUnknownOption(Schema.fromJsonString(Schema.Struct({ skills: Paths })))

export async function install(opts: InstallOptions) {
  const src = parseSource(opts.input, opts.home, opts.cwd)
  const tmp = src.type === "local" ? undefined : await clone(src)
  try {
    const base = src.type === "local" ? src.path : tmp!
    const wanted = [...opts.skills, ...(src.type !== "local" && src.skill ? [src.skill] : [])]
    const found = await discover(base, src.type === "local" ? undefined : src.subpath, wanted.length > 0)
    if (!found.length) throw new Error(`No skills found in ${opts.input}`)
    const chosen = await choose(found, wanted, opts)
    const store = storeDir(opts)
    const result: { name: string; dir: string }[] = []
    for (const item of chosen) {
      const dst = path.join(store, sanitize(item.name))
      if (!inside(store, dst) || dst === store) throw new Error(`Invalid skill name: ${item.name}`)
      await guard(src, item, dst, opts)
      await fs.rm(dst, { recursive: true, force: true })
      await copy(base, item.dir, dst)
      await record(src, base, item, opts)
      result.push({ name: item.name, dir: dst })
    }
    return result
  } finally {
    if (tmp) await fs.rm(tmp, { recursive: true, force: true })
  }
}

async function choose(found: readonly Found[], wanted: readonly string[], opts: InstallOptions) {
  if (wanted.includes("*")) return found
  if (wanted.length) {
    const names = wanted.map((item) => item.toLowerCase())
    const picked = found.filter((item) => names.includes(item.name.toLowerCase()))
    const missing = wanted.filter((item) => !found.some((skill) => skill.name.toLowerCase() === item.toLowerCase()))
    if (missing.length)
      throw new Error(
        `No matching skills: ${missing.join(", ")}. Available: ${found.map((item) => item.name).join(", ")}`,
      )
    return picked
  }
  if (found.length === 1 || opts.yes) return found
  if (opts.select) return opts.select(found)
  throw new Error(
    `Multiple skills found (${found.map((item) => item.name).join(", ")}). Pass --skill <name>, --skill '*' or -y.`,
  )
}

async function guard(src: Source, item: Found, dst: string, opts: InstallOptions) {
  if (opts.force || opts.yes) return
  const prev = await Bun.file(path.join(dst, "SKILL.md"))
    .text()
    .catch(() => undefined)
  if (prev === undefined || prev === (await Bun.file(path.join(item.dir, "SKILL.md")).text())) return
  const lock: unknown = await Bun.file(opts.global ? lockPath(opts) : path.join(opts.cwd, "skills-lock.json"))
    .json()
    .catch(() => undefined)
  const entry = Option.getOrUndefined(decodeEntry(lock))?.skills[item.name]
  const origin = src.type === "local" ? portable(src.path, opts.cwd) : src.type === "github" ? src.source : src.url
  if (entry?.source === origin) return
  throw new Error(
    `Skill "${item.name}" already exists at ${dst} with different content. Pass --force or -y to replace it.`,
  )
}

async function clone(src: Extract<Source, { type: "github" | "git" }>) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-skills-"))
  const child = Bun.spawn(
    [
      "git",
      "-c",
      "filter.lfs.required=false",
      "-c",
      "filter.lfs.smudge=",
      "-c",
      "filter.lfs.process=",
      "clone",
      "--quiet",
      "--depth",
      "1",
      ...(src.ref ? ["--branch", src.ref] : []),
      "--",
      src.url,
      dir,
    ],
    { stdin: "ignore", stdout: "ignore", stderr: "pipe", env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } },
  )
  const [stderr, code] = await Promise.all([new Response(child.stderr).text(), child.exited])
  if (code === 0) return dir
  await fs.rm(dir, { recursive: true, force: true })
  throw new Error(`git clone ${src.url}${src.ref ? ` (${src.ref})` : ""} failed: ${stderr.trim()}`)
}

async function copy(root: string, src: string, dst: string) {
  await fs.mkdir(dst, { recursive: true })
  const real = await fs.realpath(root)
  for (const entry of await fs.readdir(src, { withFileTypes: true })) {
    const from = path.join(src, entry.name)
    const to = path.join(dst, entry.name)
    const target = entry.isSymbolicLink() ? await fs.realpath(from).catch(() => undefined) : from
    if (!target || (entry.isSymbolicLink() && !inside(real, target))) continue
    const stat = await fs.stat(target)
    if (stat.isDirectory()) {
      if (!EXCLUDE_DIRS.has(entry.name)) await copy(root, target, to)
      continue
    }
    if (!stat.isFile() || EXCLUDE_FILES.has(entry.name)) continue
    await fs.copyFile(target, to)
    await fs.chmod(to, stat.mode & 0o777)
  }
}

async function record(src: Source, base: string, item: Found, opts: InstallOptions) {
  const rel = path.relative(base, item.dir).split(path.sep).join("/")
  const skillPath = rel ? `${rel}/SKILL.md` : "SKILL.md"
  if (!opts.global) {
    const computedHash = await hash(item.dir)
    return update(path.join(opts.cwd, "skills-lock.json"), 1, (skills) => {
      skills[item.name] =
        src.type === "local"
          ? { source: portable(src.path, opts.cwd), sourceType: "local", computedHash }
          : {
              source: src.type === "github" ? src.source : src.url,
              ...(src.type === "git" ? { sourceUrl: src.url } : {}),
              ...(src.ref ? { ref: src.ref } : {}),
              sourceType: src.type,
              skillPath,
              computedHash,
            }
    })
  }
  if (src.type === "local") return
  const folder = src.type === "github" ? await treeHash(base, rel) : await hash(item.dir)
  const now = new Date().toISOString()
  await update(lockPath(opts), 3, (skills) => {
    const prev = skills[item.name]
    const installedAt =
      typeof prev === "object" && prev !== null && "installedAt" in prev && typeof prev.installedAt === "string"
        ? prev.installedAt
        : now
    skills[item.name] = {
      source: src.type === "github" ? src.source : src.url,
      sourceType: src.type,
      sourceUrl: src.url,
      ...(src.ref ? { ref: src.ref } : {}),
      skillPath,
      skillFolderHash: folder,
      installedAt,
      updatedAt: now,
    }
  })
}

async function treeHash(repo: string, rel: string) {
  const child = Bun.spawn(["git", "-C", repo, "rev-parse", rel ? `HEAD:${rel}` : "HEAD^{tree}"], {
    stdin: "ignore",
    stdout: "pipe",
    stderr: "ignore",
  })
  const [out, code] = await Promise.all([new Response(child.stdout).text(), child.exited])
  return code === 0 ? out.trim() : ""
}

async function update(file: string, version: number, fn: (skills: Record<string, unknown>) => void) {
  const prev: unknown = await Bun.file(file)
    .json()
    .catch(() => undefined)
  const lock: Record<string, unknown> =
    typeof prev === "object" &&
    prev !== null &&
    "version" in prev &&
    typeof prev.version === "number" &&
    prev.version >= version &&
    "skills" in prev &&
    typeof prev.skills === "object" &&
    prev.skills !== null
      ? { ...prev }
      : { version, skills: {} }
  const skills: Record<string, unknown> = { ...(lock.skills as Record<string, unknown>) }
  fn(skills)
  const sorted =
    version === 1 ? Object.fromEntries(Object.entries(skills).toSorted(([a], [b]) => a.localeCompare(b))) : skills
  await fs.mkdir(path.dirname(file), { recursive: true })
  await Bun.write(file, JSON.stringify({ ...lock, skills: sorted }, null, 2) + (version === 1 ? "\n" : ""))
}

export async function list(opts: Scope) {
  const scopes = opts.global ? [true] : [false, true]
  const result: { scope: "project" | "global"; name: string; description: string; dir: string }[] = []
  for (const global of scopes) {
    const store = storeDir({ ...opts, global })
    const entries = await fs.readdir(store, { withFileTypes: true }).catch(() => [])
    for (const entry of entries.toSorted((a, b) => a.name.localeCompare(b.name))) {
      const dir = path.join(store, entry.name)
      const item = await read(dir, true)
      if (item)
        result.push({ scope: global ? "global" : "project", name: item.name, description: item.description, dir })
    }
  }
  return result
}

export async function remove(opts: Scope & { readonly name: string }) {
  if (!opts.name || opts.name !== sanitize(opts.name)) throw new Error(`Invalid skill name: ${opts.name}`)
  const store = storeDir(opts)
  const dir = path.join(store, opts.name)
  const stat = await fs.lstat(dir).catch(() => undefined)
  if (!stat) throw new Error(`Skill "${opts.name}" is not installed in ${store}`)
  await fs.rm(dir, { recursive: true, force: true })
  const file = opts.global ? lockPath(opts) : path.join(opts.cwd, "skills-lock.json")
  if (await fs.exists(file))
    await update(file, opts.global ? 3 : 1, (skills) => {
      delete skills[opts.name]
    })
  return dir
}

export function sanitize(name: string) {
  return (
    name
      .toLowerCase()
      .replace(/[^a-z0-9._]+/g, "-")
      .replace(/^[.-]+|[.-]+$/g, "")
      .slice(0, 255) || "unnamed-skill"
  )
}

function storeDir(opts: Scope) {
  return path.join(opts.global ? opts.home : opts.cwd, ".agents", "skills")
}

function lockPath(opts: Scope) {
  const state = opts.state ?? process.env.XDG_STATE_HOME
  return state ? path.join(state, "skills", ".skill-lock.json") : path.join(opts.home, ".agents", ".skill-lock.json")
}

async function hash(dir: string) {
  const files: { rel: string; buf: Buffer }[] = []
  const collect = async (cur: string) => {
    for (const entry of await fs.readdir(cur, { withFileTypes: true })) {
      const full = path.join(cur, entry.name)
      if (entry.isDirectory()) {
        if (entry.name !== ".git" && entry.name !== "node_modules") await collect(full)
        continue
      }
      if (entry.isFile())
        files.push({ rel: path.relative(dir, full).split(path.sep).join("/"), buf: await fs.readFile(full) })
    }
  }
  await collect(dir)
  const sum = createHash("sha256")
  for (const file of files.toSorted((a, b) => a.rel.localeCompare(b.rel))) {
    sum.update(file.rel)
    sum.update(file.buf)
  }
  return sum.digest("hex")
}

function portable(src: string, cwd: string) {
  const rel = path.relative(cwd, src).split(path.sep).join("/")
  if (!rel) return "."
  if (rel === ".." || rel.startsWith("../")) return rel
  return `./${rel}`
}

function inside(base: string, target: string) {
  const rel = path.relative(path.resolve(base), path.resolve(target))
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel))
}

export * as Skills from "./store"
