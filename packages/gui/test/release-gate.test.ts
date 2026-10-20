import { describe, expect, it } from "vitest"
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { spawnSync } from "node:child_process"
import { createHash } from "node:crypto"
import { tmpdir } from "node:os"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"

const root = join(fileURLToPath(new URL(".", import.meta.url)), "..")
const workflow = readFileSync(join(root, "../../.github/workflows/gui-release.yml"), "utf8")
const pkg: { version: string } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"))
const RELEASE_SCRIPT_TIMEOUT = 20_000
const runtime =
  process.versions.bun || process.platform !== "win32"
    ? process.versions.bun
      ? process.execPath
      : "bun"
    : join(dirname(process.execPath), "node_modules", "bun", "bin", "bun.exe")

const check = (tag: string) => {
  const res = spawnSync(runtime, ["scripts/release.ts", "check", tag], { cwd: root, encoding: "utf8" })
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

const names = (v: string) => [
  `Supercode_${v}_x64-setup.exe`,
  `Supercode_${v}_windows-x64.zip`,
  `Supercode_${v}_aarch64.dmg`,
  `Supercode_${v}_x64.dmg`,
  `Supercode_${v}_macos-arm64.app.tar.gz`,
  `Supercode_${v}_macos-x64.app.tar.gz`,
  `Supercode_${v}_amd64.deb`,
  `Supercode_${v}_amd64.AppImage`,
  `Supercode-${v}-1.x86_64.rpm`,
  "LICENSE.txt",
  "NOTICE.txt",
]

const withDir = <T>(fn: (dir: string) => T) => {
  const dir = mkdtempSync(join(tmpdir(), "release-gate-"))
  try {
    return fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const sumsOf = (dir: string, files: string[]) =>
  files
    .map(
      (f) =>
        `${createHash("sha256")
          .update(readFileSync(join(dir, f)))
          .digest("hex")}  ${f}`,
    )
    .join("\n") + "\n"

const verify = (dir: string) => {
  const res = spawnSync(runtime, ["scripts/release.ts", "verify", dir], { cwd: root, encoding: "utf8" })
  return { code: res.status, out: res.stdout + res.stderr }
}

const seed = (dir: string, files = names(pkg.version)) => {
  files.forEach((f) => writeFileSync(join(dir, f), `content of ${f}`))
  writeFileSync(join(dir, "SHA256SUMS"), sumsOf(dir, files))
}

describe("release set verification", () => {
  it("accepts the complete set whose SHA256SUMS matches", () => {
    withDir((dir) => {
      seed(dir)
      const res = verify(dir)
      expect(res.code).toBe(0)
      expect(res.out).toContain("match SHA256SUMS")
    })
  })

  it("rejects a set missing a platform package", () => {
    withDir((dir) => {
      seed(
        dir,
        names(pkg.version).filter((f) => !f.endsWith(".deb")),
      )
      const res = verify(dir)
      expect(res.code).not.toBe(0)
      expect(res.out).toContain("amd64.deb")
    })
  })

  it("rejects a file changed after checksums were written", () => {
    withDir((dir) => {
      seed(dir)
      writeFileSync(join(dir, `Supercode_${pkg.version}_amd64.AppImage`), "tampered")
      const res = verify(dir)
      expect(res.code).not.toBe(0)
      expect(res.out).toContain("amd64.AppImage")
    })
  })

  it("rejects a file that SHA256SUMS does not list", () => {
    withDir((dir) => {
      seed(dir)
      writeFileSync(join(dir, "extra.bin"), "x")
      const res = verify(dir)
      expect(res.code).not.toBe(0)
      expect(res.out).toContain("extra.bin")
    })
  })

  it("rejects a release set built for another version", () => {
    withDir((dir) => {
      seed(dir, names("0.0.0"))
      expect(verify(dir).code).not.toBe(0)
    })
  })

  it("keeps dependency installs and caches out of the write-token job", () => {
    const publish = job("publish")
    expect(publish).not.toContain("./.github/actions/setup-bun")
    expect(publish).not.toContain("actions/cache")
    expect(publish).not.toContain("bun install")
  })

  it("verifies the set in the publish job before upload", () => {
    const publish = job("publish")
    const gate = publish.indexOf("release:verify")
    expect(gate).toBeGreaterThan(publish.indexOf("sha256sum"))
    expect(gate).toBeLessThan(publish.indexOf("gh release upload"))
  })
})

describe("rollback precondition", () => {
  const git = (cwd: string, ...args: string[]) =>
    spawnSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], {
      cwd,
      encoding: "utf8",
    })

  const repo = (fn: (run: (ref: string) => { code: number | null; out: string }, dir: string) => void) =>
    withDir((dir) => {
      const gui = join(dir, "packages/gui")
      mkdirSync(join(gui, "scripts"), { recursive: true })
      mkdirSync(join(gui, "src-tauri"), { recursive: true })
      cpSync(join(root, "scripts/release.ts"), join(gui, "scripts/release.ts"))
      cpSync(join(root, "package.json"), join(gui, "package.json"))
      cpSync(join(root, "Cargo.toml"), join(gui, "Cargo.toml"))
      cpSync(join(root, "Cargo.lock"), join(gui, "Cargo.lock"))
      cpSync(join(root, "src-tauri/tauri.conf.json"), join(gui, "src-tauri/tauri.conf.json"))
      git(dir, "init", "-q")
      git(dir, "add", "-A")
      git(dir, "commit", "-q", "-m", "prior")
      writeFileSync(join(dir, "next.txt"), "next")
      git(dir, "add", "-A")
      git(dir, "commit", "-q", "-m", "current")
      fn((ref) => {
        const res = spawnSync(runtime, ["scripts/release.ts", "rollback", ref], { cwd: gui, encoding: "utf8" })
        return { code: res.status, out: res.stdout + res.stderr }
      }, dir)
    })

  it(
    "accepts an earlier ancestor with consistent versions",
    () => {
      repo((run) => {
        const res = run("HEAD~1")
        expect(res.code).toBe(0)
        expect(res.out).toContain(pkg.version)
      })
    },
    RELEASE_SCRIPT_TIMEOUT,
  )

  it(
    "rejects the current commit",
    () => {
      repo((run) => expect(run("HEAD").out).toContain("current commit"))
    },
    RELEASE_SCRIPT_TIMEOUT,
  )

  it(
    "rejects an unknown ref",
    () => {
      repo((run) => {
        const res = run("gui-v9.9.9")
        expect(res.code).not.toBe(0)
        expect(res.out).toContain("does not resolve")
      })
    },
    RELEASE_SCRIPT_TIMEOUT,
  )

  it(
    "rejects a commit that is not an ancestor of the current one",
    () => {
      repo((run, dir) => {
        git(dir, "checkout", "-q", "-b", "side", "HEAD~1")
        writeFileSync(join(dir, "side.txt"), "side")
        git(dir, "add", "-A")
        git(dir, "commit", "-q", "-m", "side")
        git(dir, "checkout", "-q", "-")
        const res = run("side")
        expect(res.code).not.toBe(0)
        expect(res.out).toContain("not an ancestor")
      })
    },
    RELEASE_SCRIPT_TIMEOUT,
  )

  it(
    "rejects a prior commit whose versions disagree",
    () => {
      repo((run, dir) => {
        const conf = join(dir, "packages/gui/src-tauri/tauri.conf.json")
        mkdirSync(dirname(conf), { recursive: true })
        writeFileSync(conf, readFileSync(conf, "utf8").replace(/"version": "[^"]+"/, '"version": "0.0.1"'))
        git(dir, "add", "-A")
        git(dir, "commit", "-q", "-m", "skew")
        writeFileSync(join(dir, "more.txt"), "more")
        git(dir, "add", "-A")
        git(dir, "commit", "-q", "-m", "after")
        const res = run("HEAD~1")
        expect(res.code).not.toBe(0)
        expect(res.out).toContain("inconsistent versions")
      })
    },
    RELEASE_SCRIPT_TIMEOUT,
  )
})
