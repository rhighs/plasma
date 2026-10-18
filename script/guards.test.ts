import { describe, expect, test } from "bun:test"
import { MAX_RUNTIME_DEPENDENCIES, TRUSTED_DEPENDENCIES, checkManifests } from "./guards"

const root = {
  path: "package.json",
  type: "module",
  trustedDependencies: [...TRUSTED_DEPENDENCIES],
}

const client = {
  path: "packages/client/package.json",
  type: "module",
  dependencies: {
    "@supercode/protocol": "workspace:*",
    "@supercode/schema": "workspace:*",
  },
}

describe("repository guards", () => {
  test("accepts the current manifest shape", () => {
    expect(checkManifests([root, client])).toEqual({ ok: true, errors: [] })
  })

  test("rejects lifecycle scripts and a dependency ceiling breach", () => {
    const result = checkManifests([
      root,
      client,
      {
        path: "packages/example/package.json",
        type: "module",
        scripts: { install: "node setup.js" },
        dependencies: Object.fromEntries(
          Array.from({ length: MAX_RUNTIME_DEPENDENCIES + 1 }, (_, index) => [`dep-${index}`, "1"]),
        ),
      },
    ])

    expect(result.ok).toBe(false)
    expect(result.errors).toContain("packages/example/package.json: forbidden install script")
    expect(result.errors).toContain(
      `packages/example/package.json: ${MAX_RUNTIME_DEPENDENCIES + 1} runtime dependencies exceeds ${MAX_RUNTIME_DEPENDENCIES}`,
    )
  })

  test("requires the client boundary and the trusted dependency allowlist", () => {
    const result = checkManifests([
      { ...root, trustedDependencies: ["esbuild"] },
      { ...client, dependencies: { "@supercode/core": "workspace:*" } },
    ])

    expect(result.ok).toBe(false)
    expect(result.errors).toContain("package.json: trustedDependencies must be esbuild, node-pty, protobufjs")
    expect(result.errors).toContain("packages/client/package.json: client cannot depend on Core or Server")
    expect(result.errors).toContain("packages/client/package.json: client must depend on @supercode/schema")
    expect(result.errors).toContain("packages/client/package.json: client must depend on @supercode/protocol")
  })
})
