import { describe, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import { join, resolve, sep } from "node:path"

const directory = resolve(import.meta.dir, "..")
const core = resolve(import.meta.dir, "../../core")
const server = resolve(import.meta.dir, "../../server")

/**
 * The point of this package is that a web shell and a native shell render the
 * same screens, so it is bundled for the browser and the module graph is
 * inspected rather than the import statements.
 *
 * `react` and `react-native` are the only things allowed to stay external.
 * Everything else — including React DOM, Expo, and any platform-specific
 * helper someone reaches for in a component — would appear as a bundled input
 * and fail this test.
 */
describe("platform neutrality", () => {
  test("the whole surface bundles for the browser with React Native as the only platform runtime", async () => {
    const build = await bundle("@supercode/remote-ui")

    // The bundle really did cover the surface rather than an empty stub.
    for (const module of [
      "src/index.ts",
      "src/paths.ts",
      "src/theme/resolve.ts",
      "src/components/screen.tsx",
      "src/screens/session.tsx",
      "src/remote/provider.tsx",
    ]) {
      expect(build.inputs.some((input) => input.endsWith(join(...module.split("/"))))).toBe(true)
    }

    // The shared data layer is *not* bundled, and that is the architecture
    // rather than an oversight: the app owns the transport, the socket and the
    // credentials, and hands them to this package as data. `remote/provider.tsx`
    // type-imports them, so there is no runtime edge — which is also why this
    // package cannot reach the control plane, or a platform API, on its own.
    expect(build.inputs.some((input) => input.includes(`${sep}remote-client${sep}src${sep}connection.ts`))).toBe(false)
    // The local runtime must not be reachable from a client component.
    expect(within(build.inputs, core)).toEqual([])
    expect(within(build.inputs, server)).toEqual([])

    // No Expo, no React Native package internals, and no Node or Bun built-in
    // in the bundled module graph.
    expect(build.inputs.filter(isPlatformModule)).toEqual([])

    // React and React Native are the only externals: a component may use a
    // primitive, and may not reach for React DOM or an Expo module.
    expect(build.externals.filter((specifier) => !isAllowedPrimitive(specifier))).toEqual([])

    // And nothing in the emitted code uses a platform global.
    expect(build.code).not.toMatch(/\b(document|window|navigator|localStorage|Bun)\b/)
    expect(build.code).not.toMatch(/\bprocess\./)
    expect(build.code).not.toContain("node:")
    expect(build.code).not.toContain("require(")
  })
})

async function bundle(specifier: string) {
  const temporary = await mkdtemp(join(import.meta.dir, ".import-boundary-"))
  const entrypoint = join(temporary, "index.ts")
  const metafile = join(temporary, "meta.json")
  const outdir = join(temporary, "out")
  try {
    await Bun.write(entrypoint, `export * from ${JSON.stringify(specifier)}`)
    const child = Bun.spawn(
      [
        process.execPath,
        "build",
        entrypoint,
        "--target=browser",
        "--format=esm",
        "--packages=bundle",
        "--external=react",
        "--external=react/*",
        "--external=react-native",
        "--external=react-native/*",
        `--metafile=${metafile}`,
        `--outdir=${outdir}`,
      ],
      { cwd: directory, stdout: "pipe", stderr: "pipe" },
    )
    const [exitCode, stdout, stderr] = await Promise.all([
      child.exited,
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
    ])
    if (exitCode !== 0) throw new Error(stdout + stderr)

    const metadata: {
      inputs: Record<string, { imports: Array<{ path: string; kind: string; external?: boolean }> }>
      outputs: Record<string, { imports: Array<{ path: string; kind: string; external?: boolean }> }>
    } = await Bun.file(metafile).json()
    const externals = Object.values(metadata.outputs)
      .flatMap((output) => output.imports)
      .filter((imported) => imported.external === true)
      .map((imported) => imported.path)
    return {
      inputs: Object.keys(metadata.inputs).map((file) => resolve(directory, file)),
      externals: [...new Set(externals)],
      code: await Bun.file(join(outdir, "index.js")).text(),
    }
  } finally {
    await rm(temporary, { recursive: true, force: true })
  }
}

/** React primitives, and the JSX runtime the compiler emits for them. */
function isAllowedPrimitive(specifier: string) {
  return (
    specifier === "react" ||
    specifier === "react-native" ||
    specifier.startsWith("react/") ||
    specifier.startsWith("react-native/")
  )
}

function isPlatformModule(input: string) {
  const rest = input.split(`${sep}node_modules${sep}`).at(-1) ?? input
  return (
    input.startsWith("node:") ||
    input.startsWith("bun:") ||
    input.includes(`${sep}expo${sep}`) ||
    input.includes(`${sep}react-native${sep}`) ||
    rest.startsWith("expo") ||
    rest.startsWith("react-native") ||
    rest.startsWith("@react-native")
  )
}

function within(inputs: ReadonlyArray<string>, dir: string) {
  const prefix = dir.endsWith(sep) ? dir : dir + sep
  return inputs.filter((input) => input === dir || input.startsWith(prefix))
}
