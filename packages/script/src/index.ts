import semver from "semver"
import path from "path"

const rootPkgPath = path.resolve(import.meta.dir, "../../../package.json")
const rootPkg = await Bun.file(rootPkgPath).json()
const expectedBunVersion = rootPkg.packageManager?.split("@")[1]

if (!expectedBunVersion) {
  throw new Error("packageManager field not found in root package.json")
}

// relax version requirement
const expectedBunVersionRange = `^${expectedBunVersion}`

if (!semver.satisfies(process.versions.bun, expectedBunVersionRange)) {
  throw new Error(`This script requires bun@${expectedBunVersionRange}, but you are using bun@${process.versions.bun}`)
}

const CHANNEL = process.env["OPENCODE_CHANNEL"] || "local"
const VERSION: string = process.env["OPENCODE_VERSION"] || rootPkg.version

export const Script = {
  get channel() {
    return CHANNEL
  },
  get version() {
    return VERSION
  },
}
console.log(`opencode script`, JSON.stringify(Script, null, 2))
