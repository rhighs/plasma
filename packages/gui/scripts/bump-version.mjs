import path from "node:path"

const root = path.resolve(import.meta.dir, "..")
const version = process.argv[2]
if (!version || !/^\d+\.\d+\.\d+$/.test(version)) {
  throw new Error("Usage: bun run --cwd packages/gui set-version X.Y.Z")
}

const manifest = path.join(root, "package.json")
await Bun.write(manifest, JSON.stringify({ ...(await Bun.file(manifest).json()), version }, null, 2) + "\n")
await replace(path.join(root, "Cargo.toml"), /^(version = ")[^"]+(")/m, "$1" + version + "$2")
await replace(path.join(root, "src-tauri/tauri.conf.json"), /("version": ")[^"]+(")/, "$1" + version + "$2")
await replace(path.join(root, "Cargo.lock"), /(name = "supercode-gui"\r?\nversion = ")[^"]+(")/, "$1" + version + "$2")

const result = Bun.spawnSync(["bun", "install", "--lockfile-only", "--ignore-scripts"], {
  cwd: path.resolve(root, "../.."),
  stdout: "inherit",
  stderr: "inherit",
})
if (result.exitCode !== 0) process.exit(result.exitCode)
console.log("GUI version " + version + "; release tag gui-v" + version)

async function replace(file, pattern, replacement) {
  const text = await Bun.file(file).text()
  if (!pattern.test(text)) throw new Error("Missing version field in " + file)
  await Bun.write(file, text.replace(pattern, replacement))
}
