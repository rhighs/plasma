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

throw new Error("Usage: bun scripts/release.ts check gui-vX.Y.Z | stage PLATFORM")
