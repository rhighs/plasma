import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { Skills } from "../src/commands/handlers/skills/store"
import { isolatedEnv } from "./fixture/environment"

let root: string
let home: string
let cwd: string

beforeEach(async () => {
  root = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), "plasma-skills-")))
  home = path.join(root, "home")
  cwd = path.join(root, "work")
  await fs.mkdir(home, { recursive: true })
  await fs.mkdir(cwd, { recursive: true })
})

afterEach(async () => {
  await fs.rm(root, { recursive: true, force: true })
})

const skill = (name: string, description = `${name} skill`, extra = "") =>
  `---\nname: ${name}\ndescription: ${description}\n${extra}---\n# ${name}\n`

async function put(file: string, text: string) {
  await fs.mkdir(path.dirname(file), { recursive: true })
  await fs.writeFile(file, text)
}

async function nested() {
  const repo = path.join(root, "nested")
  await put(path.join(repo, "README.md"), "# repo")
  await put(path.join(repo, "skills", "alpha", "SKILL.md"), skill("alpha"))
  await put(path.join(repo, "skills", "alpha", "scripts", "run.sh"), "echo hi")
  await put(path.join(repo, "skills", "tools", "beta", "SKILL.md"), skill("beta"))
  await put(path.join(repo, "skills", "hidden", "SKILL.md"), skill("hidden", "wip", "metadata:\n  internal: true\n"))
  await put(path.join(repo, "skills", "broken", "SKILL.md"), "---\nname: broken\n---\n")
  return repo
}

async function single() {
  const repo = path.join(root, "single")
  await put(path.join(repo, "SKILL.md"), skill("solo", "root skill", "license: MIT\nallowed-tools: Read\n"))
  await put(path.join(repo, "skills", "ignored", "SKILL.md"), skill("ignored"))
  return repo
}

const opts = (input: string, extra: Partial<Skills.InstallOptions> = {}): Skills.InstallOptions => ({
  input,
  global: false,
  skills: [],
  yes: false,
  force: false,
  home,
  cwd,
  ...extra,
})

describe("Skills.parseSource", () => {
  test("mirrors npx skills source formats", () => {
    expect(Skills.parseSource("vercel-labs/agent-skills", home, cwd)).toEqual({
      type: "github",
      url: "https://github.com/vercel-labs/agent-skills.git",
      source: "vercel-labs/agent-skills",
    })
    expect(Skills.parseSource("owner/repo/skills/pdf#v1", home, cwd)).toEqual({
      type: "github",
      url: "https://github.com/owner/repo.git",
      source: "owner/repo",
      ref: "v1",
      subpath: "skills/pdf",
    })
    expect(Skills.parseSource("owner/repo@pdf", home, cwd)).toMatchObject({ type: "github", skill: "pdf" })
    expect(Skills.parseSource("https://github.com/owner/repo/tree/main/skills/pdf", home, cwd)).toEqual({
      type: "github",
      url: "https://github.com/owner/repo.git",
      source: "owner/repo",
      ref: "main",
      subpath: "skills/pdf",
    })
    expect(Skills.parseSource("git@gitlab.com:org/repo.git#dev", home, cwd)).toEqual({
      type: "git",
      url: "git@gitlab.com:org/repo.git",
      source: "git@gitlab.com:org/repo.git",
      ref: "dev",
    })
    expect(Skills.parseSource("./local", home, cwd)).toEqual({ type: "local", path: path.join(cwd, "local") })
    expect(Skills.parseSource("~/skills", home, cwd)).toEqual({ type: "local", path: path.join(home, "skills") })
    expect(() => Skills.parseSource("owner/repo/../../etc", home, cwd)).toThrow("Invalid subpath")
  })
})

describe("Skills.discover", () => {
  test("finds nested skills like npx skills and skips internal or invalid ones", async () => {
    const found = await Skills.discover(await nested())
    expect(found.map((item) => item.name).toSorted()).toEqual(["alpha", "beta"])
  })

  test("follows Claude plugin marketplace manifests", async () => {
    const repo = path.join(root, "market")
    await put(
      path.join(repo, ".claude-plugin", "marketplace.json"),
      JSON.stringify({
        metadata: { pluginRoot: "./plugins" },
        plugins: [{ name: "kit", source: "./kit", skills: ["./extra/delta"] }, { source: "../outside" }],
      }),
    )
    await put(path.join(repo, "plugins", "kit", "extra", "delta", "SKILL.md"), skill("delta"))
    await put(path.join(repo, "plugins", "kit", "skills", "epsilon", "SKILL.md"), skill("epsilon"))
    await put(path.join(root, "outside", "skills", "zeta", "SKILL.md"), skill("zeta"))
    expect((await Skills.discover(repo)).map((item) => item.name)).toEqual(["delta", "epsilon"])
  })

  test("returns only the root skill when the source root has SKILL.md", async () => {
    const found = await Skills.discover(await single())
    expect(found.map((item) => item.name)).toEqual(["solo"])
    expect(found[0].dir).toBe(path.join(root, "single"))
  })
})

describe("Skills.install", () => {
  test("installs selected skills into the project store and writes skills-lock.json", async () => {
    const repo = await nested()
    const result = await Skills.install(opts(repo, { skills: ["alpha"] }))
    const dst = path.join(cwd, ".agents", "skills", "alpha")
    expect(result).toEqual([{ name: "alpha", dir: dst }])
    expect(await Bun.file(path.join(dst, "SKILL.md")).text()).toBe(skill("alpha"))
    expect(await Bun.file(path.join(dst, "scripts", "run.sh")).text()).toBe("echo hi")
    expect(await fs.exists(path.join(cwd, ".agents", "skills", "beta"))).toBe(false)
    const lock = await Bun.file(path.join(cwd, "skills-lock.json")).json()
    expect(lock).toEqual({
      version: 1,
      skills: {
        alpha: { source: "../nested", sourceType: "local", computedHash: expect.stringMatching(/^[0-9a-f]{64}$/) },
      },
    })
  })

  test("installs globally into ~/.agents/skills without a lock entry for local sources", async () => {
    const result = await Skills.install(opts(await single(), { global: true }))
    expect(result).toEqual([{ name: "solo", dir: path.join(home, ".agents", "skills", "solo") }])
    expect(await fs.exists(path.join(cwd, "skills-lock.json"))).toBe(false)
  })

  test("requires a selection when several skills are found non-interactively", async () => {
    const repo = await nested()
    await expect(Skills.install(opts(repo))).rejects.toThrow("Multiple skills found")
    expect((await Skills.install(opts(repo, { yes: true }))).map((item) => item.name).toSorted()).toEqual([
      "alpha",
      "beta",
    ])
  })

  test("uses the picker when provided", async () => {
    const result = await Skills.install(
      opts(await nested(), { select: async (found) => found.filter((item) => item.name === "beta") }),
    )
    expect(result.map((item) => item.name)).toEqual(["beta"])
  })

  test("rejects unknown --skill names", async () => {
    await expect(Skills.install(opts(await nested(), { skills: ["nope"] }))).rejects.toThrow(
      "No matching skills: nope. Available: alpha, hidden, beta",
    )
  })

  test("refuses to overwrite a different existing skill without --yes or --force", async () => {
    const dst = path.join(cwd, ".agents", "skills", "alpha")
    await put(path.join(dst, "SKILL.md"), skill("alpha", "someone else's"))
    const repo = await nested()
    await expect(Skills.install(opts(repo, { skills: ["alpha"] }))).rejects.toThrow("already exists")
    expect(await Bun.file(path.join(dst, "SKILL.md")).text()).toBe(skill("alpha", "someone else's"))
    await Skills.install(opts(repo, { skills: ["alpha"], force: true }))
    expect(await Bun.file(path.join(dst, "SKILL.md")).text()).toBe(skill("alpha"))
    await put(path.join(repo, "skills", "alpha", "SKILL.md"), skill("alpha", "updated upstream"))
    await Skills.install(opts(repo, { skills: ["alpha"] }))
    expect(await Bun.file(path.join(dst, "SKILL.md")).text()).toBe(skill("alpha", "updated upstream"))
  })

  test("sanitizes skill names so they stay inside the store", async () => {
    const repo = path.join(root, "evil")
    await put(path.join(repo, "SKILL.md"), skill('"../../Evil Skill"', "evil"))
    const result = await Skills.install(opts(repo))
    expect(result).toEqual([{ name: "../../Evil Skill", dir: path.join(cwd, ".agents", "skills", "evil-skill") }])
  })

  test("does not copy symlinks that escape the source", async () => {
    const repo = await single()
    await put(path.join(root, "secret"), "token")
    await fs.symlink(path.join(root, "secret"), path.join(repo, "leak"))
    await fs.symlink(path.join(repo, "SKILL.md"), path.join(repo, "alias.md"))
    await Skills.install(opts(repo))
    const dst = path.join(cwd, ".agents", "skills", "solo")
    expect(await fs.exists(path.join(dst, "leak"))).toBe(false)
    expect(await Bun.file(path.join(dst, "alias.md")).text()).toContain("name: solo")
  })

  test("clones git sources at a ref and records the global lock", async () => {
    const repo = path.join(root, "remote")
    await put(path.join(repo, "skills", "gamma", "SKILL.md"), skill("gamma"))
    const git = (...args: string[]) =>
      Bun.spawnSync(["git", "-C", repo, "-c", "core.hooksPath=/dev/null", ...args], { stderr: "pipe" })
    git("init", "-q", "-b", "release")
    git("-c", "user.email=t@t", "-c", "user.name=t", "add", ".")
    git("-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "init")
    const url = `file://${repo}`
    const state = path.join(root, "state")
    const result = await Skills.install(opts(`${url}#release`, { global: true, state }))
    expect(result).toEqual([{ name: "gamma", dir: path.join(home, ".agents", "skills", "gamma") }])
    const lock = await Bun.file(path.join(state, "skills", ".skill-lock.json")).json()
    expect(lock).toEqual({
      version: 3,
      skills: {
        gamma: {
          source: url,
          sourceType: "git",
          sourceUrl: url,
          ref: "release",
          skillPath: "skills/gamma/SKILL.md",
          skillFolderHash: expect.stringMatching(/^[0-9a-f]{64}$/),
          installedAt: expect.any(String),
          updatedAt: expect.any(String),
        },
      },
    })
  })
})

describe("Skills.list and Skills.remove", () => {
  test("lists both scopes and removes a skill with its lock entry", async () => {
    await Skills.install(opts(await nested(), { skills: ["alpha"] }))
    await Skills.install(opts(await single(), { global: true }))
    expect(await Skills.list({ global: false, home, cwd })).toEqual([
      {
        scope: "project",
        name: "alpha",
        description: "alpha skill",
        dir: path.join(cwd, ".agents", "skills", "alpha"),
      },
      { scope: "global", name: "solo", description: "root skill", dir: path.join(home, ".agents", "skills", "solo") },
    ])
    expect((await Skills.list({ global: true, home, cwd })).map((item) => item.name)).toEqual(["solo"])

    expect(await Skills.remove({ name: "alpha", global: false, home, cwd })).toBe(
      path.join(cwd, ".agents", "skills", "alpha"),
    )
    expect(await fs.exists(path.join(cwd, ".agents", "skills", "alpha"))).toBe(false)
    expect(await Bun.file(path.join(cwd, "skills-lock.json")).json()).toEqual({ version: 1, skills: {} })
    await expect(Skills.remove({ name: "alpha", global: false, home, cwd })).rejects.toThrow("not installed")
  })

  test("rejects names that are not plain skill directory names", async () => {
    for (const name of ["../x", "a/b", ".hidden", "", "Upper"])
      await expect(Skills.remove({ name, global: true, home, cwd })).rejects.toThrow("Invalid skill name")
  })
})

describe("plasma skills CLI", () => {
  test("install, list and remove", async () => {
    const repo = await nested()
    const installed = await cli(["skills", "install", repo, "--skill", "alpha", "-y"])
    expect(installed.stderr).toContain(path.join("broken", "SKILL.md"))
    expect(installed.exitCode).toBe(0)
    expect(installed.stdout).toContain(`Installed alpha -> ${path.join(cwd, ".agents", "skills", "alpha")}`)

    const listed = await cli(["skills", "list"])
    expect(listed.stdout).toContain("alpha")

    const global = await cli(["skills", "add", await single(), "-g"])
    expect(global.stdout).toContain(`Installed solo -> ${path.join(home, ".agents", "skills", "solo")}`)

    const removed = await cli(["skills", "remove", "alpha"])
    expect(removed.exitCode).toBe(0)
    expect(removed.stdout).toContain("Removed alpha")

    const invalid = await cli(["skills", "remove", "../etc"])
    expect(invalid.exitCode).toBe(1)
    expect(invalid.stderr).toContain("Invalid skill name")
  }, 60_000)
})

async function cli(args: string[]) {
  const cli = path.join(import.meta.dir, "..")
  const child = Bun.spawn(
    [process.execPath, `--config=${path.join(cli, "bunfig.toml")}`, "run", path.join(cli, "src/index.ts"), ...args],
    {
      cwd,
      env: isolatedEnv(root, { HOME: home, PLASMA_TEST_HOME: home }),
      stdout: "pipe",
      stderr: "pipe",
      stdin: "ignore",
    },
  )
  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ])
  return { stdout, stderr, exitCode }
}
