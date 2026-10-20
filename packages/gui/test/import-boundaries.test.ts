import { describe, expect, it } from "vitest"
import { readdir, readFile } from "node:fs/promises"
import { join, relative } from "node:path"
import { fileURLToPath } from "node:url"

const directory = join(fileURLToPath(new URL(".", import.meta.url)), "..")
const TREE_SCAN_TIMEOUT = 20_000

/**
 * Client code may depend on Schema, Protocol and the generated Client, and
 * nothing else: reaching the runtime, the server or the CLI from a desktop
 * client would make this package a second execution owner instead of a client
 * of the single one (see `AGENTS.md` and docs/architecture.md). The upstream
 * tree typechecks as an application, so a bundling test is not the right
 * proof here; the import graph is inspected directly.
 */
describe("import boundaries", () => {
  it(
    "never imports @supercode/core, @supercode/server or @supercode/cli",
    async () => {
      const imports = await collectSupercodeImports()
      expect(imports.filter((specifier) => isForbidden(specifier))).toEqual([])
    },
    TREE_SCAN_TIMEOUT,
  )

  it(
    "limits @supercode imports to schema, protocol and client",
    async () => {
      const imports = await collectSupercodeImports()
      expect(imports.filter((specifier) => !isAllowed(specifier))).toEqual([])
    },
    TREE_SCAN_TIMEOUT,
  )

  it(
    "scans the package's source rather than an empty set",
    async () => {
      // A walker that silently finds no files would make the assertions above
      // meaningless, so the scanned set is asserted to be the real tree.
      const scanned = await scannedFiles()
      expect(scanned.length).toBeGreaterThan(100)
      expect(scanned.some((file) => file.endsWith("main.tsx"))).toBe(true)
      expect(scanned.some((file) => file.endsWith("vite.config.ts"))).toBe(true)
    },
    TREE_SCAN_TIMEOUT,
  )
})

const allowed = ["schema", "protocol", "client"]

const ignoredDirectories = new Set([
  "node_modules",
  "dist",
  "build",
  "coverage",
  "target",
  "playwright-report",
  "test-results",
  ".git",
])

function isAllowed(specifier: string) {
  const name = specifier.split("/")[1] ?? ""
  return allowed.includes(name)
}

function isForbidden(specifier: string) {
  const name = specifier.split("/")[1] ?? ""
  return ["core", "server", "cli"].includes(name)
}

async function collectSupercodeImports() {
  if (supercodeImports) return supercodeImports
  supercodeImports = findSupercodeImports()
  return supercodeImports
}

let supercodeImports: Promise<string[]> | undefined

async function findSupercodeImports() {
  const specifiers = new Set<string>()
  for (const contents of await Promise.all((await scannedFiles()).map((file) => readFile(file, "utf8")))) {
    for (const match of contents.matchAll(/(?:from\s*|import\s*\(\s*|require\s*\(\s*)["'](@supercode\/[^"']+)["']/g)) {
      specifiers.add(match[1])
    }
  }
  return [...specifiers]
}

async function scannedFiles() {
  if (sourceFiles) return sourceFiles
  sourceFiles = findSourceFiles()
  return sourceFiles
}

let sourceFiles: Promise<string[]> | undefined

async function findSourceFiles() {
  const files: string[] = []
  await walk(directory, files)
  return files
}

async function walk(path: string, files: string[]) {
  for (const entry of await readdir(path, { withFileTypes: true })) {
    if (entry.name.startsWith(".") || ignoredDirectories.has(entry.name)) continue
    const child = join(path, entry.name)
    if (entry.isDirectory()) {
      await walk(child, files)
      continue
    }
    if (/\.(ts|tsx|js|jsx|mjs|cjs)$/.test(entry.name)) files.push(relative(directory, child))
  }
}
