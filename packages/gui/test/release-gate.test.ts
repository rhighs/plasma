import { describe, expect, it } from "vitest"
import { readFileSync } from "node:fs"
import { spawnSync } from "node:child_process"
import { join } from "node:path"
import { fileURLToPath } from "node:url"

const root = join(fileURLToPath(new URL(".", import.meta.url)), "..")
const workflow = readFileSync(join(root, "../../.github/workflows/gui-release.yml"), "utf8")
const pkg: { version: string } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"))

const check = (tag: string) => {
  const res = spawnSync("bun", ["scripts/release.ts", "check", tag], { cwd: root, encoding: "utf8" })
  return { code: res.status, out: res.stdout + res.stderr }
}

const job = (name: string) => {
  const blocks = workflow.split("\njobs:\n")[1].split(/\n(?=  [a-z-]+:\n)/)
  return blocks.find((b) => b.startsWith(`  ${name}:`)) ?? ""
}

describe("release version gate", () => {
  it("accepts the tag matching package, Cargo, lockfile and Tauri versions", () => {
    const res = check(`gui-v${pkg.version}`)
    expect(res.code).toBe(0)
    expect(res.out).toContain("all versions match")
  })

  it("rejects a tag that does not match the checked-in version", () => {
    const res = check("gui-v0.0.0")
    expect(res.code).not.toBe(0)
    expect(res.out).toContain("must all match")
  })

  it("rejects a tag without the gui-v prefix", () => {
    expect(check(`v${pkg.version}`).code).not.toBe(0)
  })
})

describe("release workflow gate", () => {
  it("runs version, root check and GUI tests before any build", () => {
    const gate = job("check")
    expect(gate).toContain('release:check "$RELEASE_TAG"')
    expect(gate).toContain("run: bun run check")
    expect(gate).toContain("packages/gui test")
  })

  it("builds only after the check job and publishes only after every build", () => {
    expect(job("desktop")).toContain("needs: check")
    expect(job("rpm")).toContain("needs: check")
    expect(job("publish")).toContain("needs: [desktop, rpm]")
  })

  it("limits write permission to the publish job", () => {
    expect(workflow.match(/contents: write/g)).toHaveLength(1)
    expect(job("publish")).toContain("contents: write")
    expect(workflow.split("\njobs:")[0]).toContain("contents: read")
  })

  it("pins every action to a commit SHA", () => {
    const uses = [...workflow.matchAll(/uses: (\S+)/g)].map((m) => m[1]).filter((u) => !u.startsWith("./"))
    expect(uses.length).toBeGreaterThan(0)
    uses.forEach((u) => expect(u).toMatch(/@[0-9a-f]{40}$/))
  })

  it("does not rewrite tags or persist checkout credentials", () => {
    expect(workflow).not.toMatch(/git push|--force/)
    const checkouts = workflow.match(/actions\/checkout@/g)?.length ?? 0
    expect(workflow.match(/persist-credentials: false/g)?.length).toBe(checkouts)
  })
})
