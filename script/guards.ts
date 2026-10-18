#!/usr/bin/env bun

import { Glob } from "bun"
import { join } from "node:path"
import { fileURLToPath } from "node:url"

type Manifest = {
  path: string
  type?: string
  dependencies?: Record<string, string>
  scripts?: Record<string, string>
  trustedDependencies?: string[]
}

type GuardResult = {
  ok: boolean
  errors: string[]
}

// The current GUI package uses 54 runtime dependencies. Six more allow a
// justified adapter without hiding dependency growth behind an unbounded list;
// a lower ceiling rejects the checked-in tree, while a higher one weakens the
// review signal.
export const MAX_RUNTIME_DEPENDENCIES = 60

const LIFECYCLE_SCRIPTS = ["preinstall", "install", "postinstall"]

// These native packages are the minimum required by the checked-in Bun build;
// adding another entry requires a dependency review and a matching reason.
export const TRUSTED_DEPENDENCIES = ["esbuild", "node-pty", "protobufjs"] as const

export function checkManifests(manifests: readonly Manifest[]): GuardResult {
  const errors = manifests.flatMap((manifest) => {
    const packageErrors = []
    const dependencyCount = Object.keys(manifest.dependencies ?? {}).length

    if (manifest.type !== "module") packageErrors.push(`${manifest.path}: package type must be module`)
    if (dependencyCount > MAX_RUNTIME_DEPENDENCIES) {
      packageErrors.push(
        `${manifest.path}: ${dependencyCount} runtime dependencies exceeds ${MAX_RUNTIME_DEPENDENCIES}`,
      )
    }

    for (const script of LIFECYCLE_SCRIPTS) {
      if (manifest.scripts?.[script] !== undefined) packageErrors.push(`${manifest.path}: forbidden ${script} script`)
    }

    return packageErrors
  })

  const root = manifests.find((manifest) => manifest.path === "package.json")
  if (root) {
    const trusted = [...(root.trustedDependencies ?? [])].sort()
    const expected = [...TRUSTED_DEPENDENCIES].sort()
    if (JSON.stringify(trusted) !== JSON.stringify(expected)) {
      errors.push(`package.json: trustedDependencies must be ${expected.join(", ")}`)
    }
  } else {
    errors.push("package.json: root manifest is required")
  }

  const client = manifests.find((manifest) => manifest.path === "packages/client/package.json")
  if (client) {
    const dependencies = new Set(Object.keys(client.dependencies ?? {}))
    if (dependencies.has("@supercode/core") || dependencies.has("@supercode/server")) {
      errors.push("packages/client/package.json: client cannot depend on Core or Server")
    }
    for (const required of ["@supercode/schema", "@supercode/protocol"]) {
      if (!dependencies.has(required)) errors.push(`packages/client/package.json: client must depend on ${required}`)
    }
  } else {
    errors.push("packages/client/package.json: client manifest is required")
  }

  return { ok: errors.length === 0, errors }
}

if (import.meta.main) {
  const root = join(fileURLToPath(new URL(".", import.meta.url)), "..")
  const files = [
    "package.json",
    ...(await Array.fromAsync(new Glob("packages/*/package.json").scan({ cwd: root }))),
    ...(await Array.fromAsync(new Glob("plugins/*/package.json").scan({ cwd: root }))),
  ]
  const manifests = await Promise.all(
    files.map(async (path) => readManifest(path, await Bun.file(join(root, path)).json())),
  )
  const result = checkManifests(manifests)
  if (!result.ok) {
    for (const error of result.errors) console.error(error)
    process.exit(1)
  }
}

function readManifest(path: string, value: unknown): Manifest {
  path = path.replaceAll("\\", "/")
  if (!isRecord(value)) throw new Error(`${path}: package manifest must be an object`)
  return {
    path,
    type: readString(value.type),
    dependencies: readStringRecord(value.dependencies, path, "dependencies"),
    scripts: readStringRecord(value.scripts, path, "scripts"),
    trustedDependencies: readStringArray(value.trustedDependencies, path, "trustedDependencies"),
  }
}

function readString(value: unknown) {
  return value === undefined ? undefined : typeof value === "string" ? value : undefined
}

function readStringRecord(value: unknown, path: string, field: string) {
  if (value === undefined) return undefined
  if (!isRecord(value) || Object.values(value).some((item) => typeof item !== "string")) {
    throw new Error(`${path}: ${field} must be a string record`)
  }
  return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, String(item)]))
}

function readStringArray(value: unknown, path: string, field: string) {
  if (value === undefined) return undefined
  if (!Array.isArray(value) || !value.every((item): item is string => typeof item === "string")) {
    throw new Error(`${path}: ${field} must be a string array`)
  }
  return value
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}
