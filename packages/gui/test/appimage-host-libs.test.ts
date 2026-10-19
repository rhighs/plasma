import { describe, expect, it } from "vitest"
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { spawnSync } from "node:child_process"
import { tmpdir } from "node:os"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"

const root = join(fileURLToPath(new URL(".", import.meta.url)), "..")
const script = join(root, "scripts/assert-appimage-host-libs.sh")
const workflow = readFileSync(join(root, "../../.github/workflows/gui-release.yml"), "utf8")
const pkg: { scripts: Record<string, string> } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"))
const posix = process.platform !== "win32"

type Opts = { files?: Record<string, string>; skipNotices?: boolean }

const run = (opts: Opts = {}) => {
  const dir = mkdtempSync(join(tmpdir(), "appimage-test-"))
  try {
    const tree = join(dir, "tree")
    const doc = join(tree, "usr/share/doc/supercode-gui")
    mkdirSync(doc, { recursive: true })
    if (!opts.skipNotices) {
      copyFileSync(join(root, "LICENSE"), join(doc, "LICENSE"))
      copyFileSync(join(root, "NOTICE"), join(doc, "NOTICE"))
    }
    writeFileSync(join(tree, "AppRun"), "#!/bin/sh\nexec usr/bin/supercode-gui\n")
    Object.entries(opts.files ?? {}).forEach(([k, v]) => {
      mkdirSync(dirname(join(tree, k)), { recursive: true })
      writeFileSync(join(tree, k), v)
    })
    const image = join(dir, "Supercode_0.0.0_amd64.AppImage")
    writeFileSync(image, `#!/bin/sh\n[ "$1" = "--appimage-extract" ] || exit 64\ncp -R '${tree}' squashfs-root\n`)
    chmodSync(image, 0o755)
    const res = spawnSync("bash", [script, image], { encoding: "utf8" })
    return { code: res.status, err: res.stderr }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

describe.skipIf(!posix)("assert-appimage-host-libs.sh", () => {
  it("accepts a repacked layout with notices and no bundled libraries", () => {
    expect(run().code).toBe(0)
  })

  it("rejects a bundled libwebkit2gtk", () => {
    const res = run({ files: { "usr/lib/libwebkit2gtk-4.1.so.0": "x" } })
    expect(res.code).toBe(1)
    expect(res.err).toContain("libwebkit2gtk-4.1.so.0")
  })

  it("rejects any other bundled shared library", () => {
    const res = run({ files: { "usr/lib/libglib-2.0.so.0.7": "x" } })
    expect(res.code).toBe(1)
    expect(res.err).toContain("bundled shared libraries")
  })

  it("rejects the linuxdeploy GTK hook file", () => {
    const res = run({ files: { "apprun-hooks/linuxdeploy-plugin-gtk.sh": "x" } })
    expect(res.code).toBe(1)
    expect(res.err).toContain("linuxdeploy GTK hook")
  })

  it("rejects an AppRun that sources the GTK hook", () => {
    const res = run({ files: { AppRun: "#!/bin/sh\n. apprun-hooks/linuxdeploy-plugin-gtk.sh\n" } })
    expect(res.code).toBe(1)
    expect(res.err).toContain("linuxdeploy GTK hook")
  })

  it("rejects a missing legal notice", () => {
    const res = run({ skipNotices: true })
    expect(res.code).toBe(1)
    expect(res.err).toContain("bundled LICENSE")
  })
})

describe("release path invokes repack and assertion", () => {
  it("build:linux repacks after tauri build", () => {
    expect(pkg.scripts["build:linux"]).toMatch(/tauri build .*appimage.* && bash scripts\/repack-appimage\.sh$/)
  })

  it("the root release workflow builds then asserts the AppImage on Linux", () => {
    const build = workflow.indexOf('run: bun run --cwd packages/gui "${{ matrix.script }}"')
    const assert = workflow.indexOf("run: bash packages/gui/scripts/assert-appimage-host-libs.sh")
    const stage = workflow.indexOf('release:stage "${{ matrix.platform }}"')
    expect(build).toBeGreaterThan(-1)
    expect(assert).toBeGreaterThan(build)
    expect(stage).toBeGreaterThan(assert)
    expect(workflow).toMatch(/Verify AppImage uses host libraries\n\s+if: runner\.os == 'Linux'/)
    expect(workflow).toMatch(/platform: linux-x64\n\s+script: build:linux/)
  })

  it("verify:appimage runs the host-library assertion", () => {
    expect(pkg.scripts["verify:appimage"]).toBe("bash scripts/assert-appimage-host-libs.sh")
  })

  it("the repack script drops bundled libraries and the GTK hook", () => {
    const repack = readFileSync(join(root, "scripts/repack-appimage.sh"), "utf8")
    expect(repack).toContain('rm -rf "$appdir/usr/lib" "$appdir/apprun-hooks"')
    expect(repack).toContain("sha256sum")
  })

  it("updater artifacts stay disabled on Linux while repack would invalidate signatures", () => {
    const conf: { bundle: { createUpdaterArtifacts: boolean } } = JSON.parse(
      readFileSync(join(root, "src-tauri/tauri.linux.conf.json"), "utf8"),
    )
    expect(conf.bundle.createUpdaterArtifacts).toBe(false)
  })
})
