import semver from "semver"
import path from "path"

const rootPkgPath = path.resolve(import.meta.dir, "../../../package.json")
const rootPkg = await Bun.file(rootPkgPath).json()
const expectedBunVersion = rootPkg.packageManager?.split("@")[1]

if (!expectedBunVersion) {
  throw new Error("packageManager field not found in root package.json")
}

const expectedBunVersionRange = `^${expectedBunVersion}`

if (!semver.satisfies(process.versions.bun, expectedBunVersionRange)) {
  throw new Error(`This script requires bun@${expectedBunVersionRange}, but you are using bun@${process.versions.bun}`)
}

const CHANNEL = process.env["SUPERCODE_CHANNEL"] || "stable"
const VERSION: string = process.env["SUPERCODE_VERSION"] || `${rootPkg.version}+${build()}`

function build(): string {
  const git = (...args: string[]) =>
    Bun.spawnSync(["git", ...args], { cwd: path.dirname(rootPkgPath) })
      .stdout.toString()
      .trim()
  const sha = git("rev-parse", "--short", "HEAD")
  return git("status", "--porcelain", "--untracked-files=no") ? `${sha}.dirty.${Date.now()}` : sha
}

export const Script: { readonly channel: string; readonly version: string } = {
  get channel() {
    return CHANNEL
  },
  get version() {
    return VERSION
  },
}
console.log(`supercode script`, JSON.stringify(Script, null, 2))
