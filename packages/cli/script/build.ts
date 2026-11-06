#!/usr/bin/env bun

import { existsSync, readdirSync } from "fs"
import { chmod, copyFile, mkdir, mkdtemp, rename, rm } from "fs/promises"
import path from "path"
import { Script } from "@plasma/script"
import type { BunPlugin } from "bun"
import { resolvePlasmaPty } from "./opencode-pty"

const dir = path.resolve(import.meta.dirname, "..")
const binary = "plasma"
// Every supported Bun compile target, with the Rust triple for its sidecar.
const targets = {
  "darwin-arm64": "aarch64-apple-darwin",
  "darwin-x64": "x86_64-apple-darwin",
  "linux-x64": "x86_64-unknown-linux-gnu",
  "linux-arm64": "aarch64-unknown-linux-gnu",
  "linux-x64-musl": "x86_64-unknown-linux-musl",
  "linux-arm64-musl": "aarch64-unknown-linux-musl",
  "windows-x64": "x86_64-pc-windows-msvc",
} as const
type Target = keyof typeof targets
process.chdir(dir)

// Cross-target builds need that target's native packages: run `bun install --os=<os> --cpu=<arch>` first.
const requested = process.argv.find((arg) => arg.startsWith("--target="))?.slice("--target=".length)
const target = requested?.replace(/^bun-/, "") ?? hostTarget()
if (!(target in targets))
  throw new Error(
    `Unsupported build target: ${target}. plasma builds on macOS and Linux (glibc or musl) for x64 and arm64, and Windows for x64: ${Object.keys(targets).join(", ")}`,
  )
const triple = targets[target as Target]
const [os, arch] = target.split("-")
const libc = os === "linux" ? (target.endsWith("-musl") ? "musl" : "glibc") : undefined
// Node packages name Windows `win32`; Bun's compile targets name it `windows`.
const platform = os === "windows" ? "win32" : os
const exe = os === "windows" ? ".exe" : ""
const outfile = path.join(dir, "dist", ...(requested === undefined ? [] : [target, "bin"]), `${binary}${exe}`)

const plasmaPty = await resolvePlasmaPty({ platform, arch, ...(libc ? { libc } : {}) })
const plasmaPtyPlugin: BunPlugin = {
  name: "opencode-pty-binary",
  setup(build) {
    build.onLoad({ filter: /persistent-pty[/\\]pty-binding\.ts$/ }, () => ({
      loader: "js",
      contents: plasmaPty
        ? `import file from ${JSON.stringify(plasmaPty.source)} with { type: "file" }
export default { path: file, version: ${JSON.stringify(plasmaPty.version)}, sha256: ${JSON.stringify(plasmaPty.sha256)} }`
        : "export default undefined",
    }))
  },
}
const parcelWatcherPackage = `@parcel/watcher-${platform}-${arch}${libc ? `-${libc}` : ""}`
const parcelWatcherPlugin: BunPlugin = {
  name: "parcel-watcher-binding",
  setup(build) {
    build.onLoad({ filter: /filesystem[/\\]watcher-binding\.ts$/ }, () => ({
      contents: `export default () => require(${JSON.stringify(parcelWatcherPackage)})`,
      loader: "js",
    }))
  },
}

// Bun embeds sourcemaps in the executable but also writes .map files next to it; stage them away from dist.
await mkdir(path.dirname(outfile), { recursive: true })
const staging = await mkdtemp(path.join(path.dirname(outfile), ".build-"))
console.log(`building ${binary} ${Script.version} (${Script.channel}) for ${target}`)
const result = await Bun.build({
  entrypoints: ["./src/index.ts"],
  tsconfig: "./tsconfig.json",
  plugins: [parcelWatcherPlugin, plasmaPtyPlugin],
  external: ["node-gyp"],
  format: "esm",
  minify: true,
  bytecode: true,
  sourcemap: "inline",
  splitting: true,
  compile: {
    autoloadBunfig: false,
    autoloadDotenv: false,
    autoloadTsconfig: true,
    autoloadPackageJson: true,
    target: `bun-${target}` as Bun.Build.CompileTarget,
    outfile: path.join(staging, path.basename(outfile)),
    execArgv: ["--smol", `--user-agent=${binary}/${Script.version}`, "--use-system-ca", "--no-warnings", "--"],
  },
  define: {
    PLASMA_VERSION: `'${Script.version}'`,
    PLASMA_CLI_NAME: `'${binary}'`,
    PLASMA_CHANNEL: `'${Script.channel}'`,
    PLASMA_ARTIFACT: `'cli'`,
    PLASMA_LIBC: libc ? `'${libc}'` : "undefined",
    // FFF_LIBC selects the fff native lib variant: "musl" or "gnu".
    FFF_LIBC: libc ? `'${libc === "musl" ? "musl" : "gnu"}'` : "undefined",
  },
})

if (result.success) await rename(path.join(staging, path.basename(outfile)), outfile)
await rm(staging, { recursive: true, force: true })
if (!result.success) {
  for (const log of result.logs) console.error(log)
  process.exit(1)
}
console.log(outfile)

// The interactive client is a Rust sidecar; the CLI resolves it next to its own executable.
const workspace = path.resolve(dir, "..", "..")
// Pinned so the copy below finds the binary even when CARGO_TARGET_DIR or `build.target-dir` points elsewhere.
const cargoTarget = path.join(workspace, "target")
console.log(`building plasma-tui for ${target}`)
const cargo = Bun.spawn(
  [
    "cargo",
    "build",
    "--release",
    "--locked",
    "-p",
    "plasma-tui",
    "--target-dir",
    cargoTarget,
    ...(requested === undefined ? [] : ["--target", triple]),
  ],
  { cwd: workspace, stdout: "inherit", stderr: "inherit" },
)
if ((await cargo.exited) !== 0) {
  console.error("cargo build -p plasma-tui failed; install Rust from https://rustup.rs")
  process.exit(1)
}
// Replace by rename: overwriting a running, code-signed binary in place kills it on macOS.
const sidecar = path.join(path.dirname(outfile), `plasma-tui${exe}`)
await copyFile(
  path.join(cargoTarget, ...(requested === undefined ? [] : [triple]), "release", `plasma-tui${exe}`),
  `${sidecar}.tmp`,
)
await chmod(`${sidecar}.tmp`, 0o755)
await rename(`${sidecar}.tmp`, sidecar)
console.log(sidecar)

/** The host target. Linux picks musl when the host C library is musl (Alpine), since Bun ships a musl build there. */
function hostTarget() {
  const host = `${process.platform === "win32" ? "windows" : process.platform}-${process.arch}`
  if (process.platform !== "linux") return host
  // musl installs its dynamic loader as /lib/ld-musl-<arch>.so.1; glibc never does.
  return existsSync("/lib") && readdirSync("/lib").some((file) => file.startsWith("ld-musl-")) ? `${host}-musl` : host
}
