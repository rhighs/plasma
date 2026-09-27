#!/usr/bin/env bun

import { mkdir, mkdtemp, rename, rm } from "fs/promises"
import path from "path"
import { Script } from "@opencode/script"
import { createSolidTransformPlugin } from "@opentui/solid/bun-plugin"
import type { BunPlugin } from "bun"
import { resolveOpencodePty } from "./opencode-pty"

const dir = path.resolve(import.meta.dirname, "..")
const binary = "ocl"
const targets = ["darwin-arm64", "linux-x64"] as const
process.chdir(dir)

// Cross-target builds need that target's native packages: run `bun install --os=<os> --cpu=<arch>` first.
const requested = process.argv.find((arg) => arg.startsWith("--target="))?.slice("--target=".length)
const target = requested?.replace(/^bun-/, "") ?? `${process.platform}-${process.arch}`
if (!targets.some((item) => item === target))
  throw new Error(`Unsupported build target: ${target} (expected one of ${targets.join(", ")})`)
const [os, arch] = target.split("-")
const outfile = requested === undefined ? path.join(dir, "dist", binary) : path.join(dir, "dist", target, "bin", binary)

const opencodePty = await resolveOpencodePty({ platform: os, arch, ...(os === "linux" ? { libc: "glibc" } : {}) })
const opencodePtyPlugin: BunPlugin = {
  name: "opencode-pty-binary",
  setup(build) {
    build.onLoad({ filter: /persistent-pty[/\\]pty-binding\.ts$/ }, () => ({
      loader: "js",
      contents: opencodePty
        ? `import file from ${JSON.stringify(opencodePty.source)} with { type: "file" }
export default { path: file, version: ${JSON.stringify(opencodePty.version)}, sha256: ${JSON.stringify(opencodePty.sha256)} }`
        : "export default undefined",
    }))
  },
}
const parcelWatcherPackage = `@parcel/watcher-${target}${os === "linux" ? "-glibc" : ""}`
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
  plugins: [createSolidTransformPlugin(), parcelWatcherPlugin, opencodePtyPlugin],
  external: ["node-gyp"],
  format: "esm",
  minify: true,
  bytecode: true,
  sourcemap: Script.channel === "dev" || Script.channel === "local" ? "inline" : "none",
  splitting: true,
  compile: {
    autoloadBunfig: false,
    autoloadDotenv: false,
    autoloadTsconfig: true,
    autoloadPackageJson: true,
    target: `bun-${target}` as Bun.Build.CompileTarget,
    outfile: path.join(staging, binary),
    execArgv: ["--smol", `--user-agent=${binary}/${Script.version}`, "--use-system-ca", "--no-warnings", "--"],
  },
  define: {
    OPENCODE_VERSION: `'${Script.version}'`,
    OPENCODE_CLI_NAME: `'${binary}'`,
    OPENCODE_CHANNEL: `'${Script.channel}'`,
    OPENCODE_ARTIFACT: `'cli'`,
    OPENCODE_LIBC: os === "linux" ? `'glibc'` : "undefined",
    // FFF_LIBC selects the fff native lib variant: "musl" or "gnu".
    FFF_LIBC: os === "linux" ? `'gnu'` : "undefined",
    ...(os === "linux" ? { "process.env.OPENTUI_LIBC": JSON.stringify("glibc") } : {}),
  },
})

if (result.success) await rename(path.join(staging, binary), outfile)
await rm(staging, { recursive: true, force: true })
if (!result.success) {
  for (const log of result.logs) console.error(log)
  process.exit(1)
}
console.log(outfile)
