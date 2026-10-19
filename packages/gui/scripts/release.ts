import path from "node:path"
import { mkdir } from "node:fs/promises"
import metadata from "../package.json"
import tauri from "../src-tauri/tauri.conf.json"

const root = path.resolve(import.meta.dir, "..")
const operation = process.argv[2]
const value = process.argv[3] ?? ""

if (operation === "check") {
  const cargo = /^version = "([^"]+)"/m.exec(await Bun.file(path.join(root, "Cargo.toml")).text())?.[1]
  const locked = /name = "supercode-gui"\r?\nversion = "([^"]+)"/.exec(
    await Bun.file(path.join(root, "Cargo.lock")).text(),
  )?.[1]
  if (
    value !== `gui-v${metadata.version}` ||
    cargo !== metadata.version ||
    locked !== cargo ||
    tauri.version !== cargo
  ) {
    throw new Error(`Release tag, package.json, Cargo.toml, Cargo.lock and Tauri must all match ${metadata.version}`)
  }
  console.log(`Release ${value}: all versions match`)
  process.exit(0)
}

if (operation === "stage") {
  const patterns =
    value === "windows-x64"
      ? [`nsis/Supercode_${metadata.version}_x64-setup.exe`]
      : value === "macos-arm64" || value === "macos-x64"
        ? [`dmg/Supercode_${metadata.version}_${value === "macos-arm64" ? "aarch64" : "x64"}.dmg`]
        : value === "linux-x64"
          ? [`deb/Supercode_${metadata.version}_amd64.deb`, `appimage/Supercode_${metadata.version}_amd64.AppImage`]
          : value === "linux-rpm"
            ? [`rpm/Supercode-${metadata.version}-*.x86_64.rpm`]
            : undefined
  if (!patterns) throw new Error("Expected windows-x64, macos-arm64, macos-x64, linux-x64 or linux-rpm")
  const output = path.join(root, "release-artifacts")
  const bundle = path.join(root, "target/release/bundle")
  await mkdir(output, { recursive: true })
  await Promise.all(
    patterns.map(async (pattern) => {
      const files = await Array.fromAsync(new Bun.Glob(pattern).scan({ cwd: bundle, absolute: true }))
      if (files.length !== 1) throw new Error(`Expected one ${pattern}, found ${files.length}`)
      await Bun.write(path.join(output, path.basename(files[0])), Bun.file(files[0]))
    }),
  )
  if (value === "windows-x64" || value.startsWith("macos-")) {
    const windows = value === "windows-x64"
    const archive = path.join(output, `Supercode_${metadata.version}_${value}.${windows ? "zip" : "app.tar.gz"}`)
    const result = Bun.spawnSync(
      [
        windows ? path.join(process.env.SystemRoot ?? "C:\\Windows", "System32/tar.exe") : "tar",
        windows ? "-a" : "-z",
        "-cf",
        archive,
        "-C",
        root,
        "LICENSE",
        "NOTICE",
        "-C",
        windows ? path.join(root, "target/release") : path.join(bundle, "macos"),
        windows ? "supercode-gui.exe" : "Supercode.app",
      ],
      { stdout: "inherit", stderr: "inherit" },
    )
    if (result.exitCode !== 0) throw new Error(`Could not package ${archive}`)
  }
  console.log(`Staged ${value} in ${output}`)
  process.exit(0)
}

if (operation === "verify") {
  const dir = path.resolve(value || path.join(root, "release-artifacts"))
  const names = (await Array.fromAsync(new Bun.Glob("*").scan({ cwd: dir }))).sort()
  const v = metadata.version
  const expected = [
    `Supercode_${v}_x64-setup.exe`,
    `Supercode_${v}_windows-x64.zip`,
    `Supercode_${v}_aarch64.dmg`,
    `Supercode_${v}_x64.dmg`,
    `Supercode_${v}_macos-arm64.app.tar.gz`,
    `Supercode_${v}_macos-x64.app.tar.gz`,
    `Supercode_${v}_amd64.deb`,
    `Supercode_${v}_amd64.AppImage`,
    "LICENSE.txt",
    "NOTICE.txt",
  ]
  const rpm = new Bun.Glob(`Supercode-${v}-*.x86_64.rpm`)
  const missing = [...expected, "SHA256SUMS"].filter((n) => !names.includes(n))
  if (!names.some((n) => rpm.match(n))) missing.push(`Supercode-${v}-*.x86_64.rpm`)
  if (missing.length) throw new Error(`Release set is incomplete, missing: ${missing.join(", ")}`)
  const sums = new Map(
    (await Bun.file(path.join(dir, "SHA256SUMS")).text())
      .split("\n")
      .filter(Boolean)
      .map((l) => [l.slice(66).replace(/^\*/, ""), l.slice(0, 64)] as const),
  )
  const files = names.filter((n) => n !== "SHA256SUMS")
  const bad = await Promise.all(
    files.map(async (n) => {
      const hash = new Bun.CryptoHasher("sha256").update(await Bun.file(path.join(dir, n)).arrayBuffer()).digest("hex")
      return sums.get(n) === hash ? undefined : n
    }),
  )
  const stray = [...sums.keys()].filter((n) => !files.includes(n))
  const failed = [...bad.filter((n) => n !== undefined), ...stray]
  if (failed.length) throw new Error(`SHA256SUMS does not match the release files: ${failed.join(", ")}`)
  console.log(`Release ${v}: ${files.length} files match SHA256SUMS`)
  process.exit(0)
}

if (operation === "rollback") {
  const git = (...args: string[]) => Bun.spawnSync(["git", ...args], { cwd: root, stdout: "pipe", stderr: "pipe" })
  const sha = git("rev-parse", "--verify", `${value}^{commit}`)
  if (sha.exitCode !== 0) throw new Error(`Rollback target ${value} does not resolve to a commit`)
  const prior = sha.stdout.toString().trim()
  if (prior === git("rev-parse", "HEAD").stdout.toString().trim())
    throw new Error("Rollback target is the current commit")
  if (git("merge-base", "--is-ancestor", prior, "HEAD").exitCode !== 0)
    throw new Error(`Rollback target ${prior} is not an ancestor of the current commit`)
  const show = (file: string) => git("show", `${prior}:packages/gui/${file}`).stdout.toString()
  const pkg: { version: string } = JSON.parse(show("package.json"))
  const cargo = /^version = "([^"]+)"/m.exec(show("Cargo.toml"))?.[1]
  const conf: { version: string } = JSON.parse(show("src-tauri/tauri.conf.json"))
  if (cargo !== pkg.version || conf.version !== pkg.version)
    throw new Error(`Rollback target ${prior} has inconsistent versions: ${pkg.version}, ${cargo}, ${conf.version}`)
  console.log(`Rollback to ${prior} (${pkg.version}) is a redeploy of an ancestor with consistent versions`)
  process.exit(0)
}

throw new Error("Usage: bun scripts/release.ts check gui-vX.Y.Z | stage PLATFORM | verify [DIR] | rollback PRIOR_REF")
