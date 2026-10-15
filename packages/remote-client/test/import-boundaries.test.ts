import { describe, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import { join, resolve, sep } from "node:path"

const directory = resolve(import.meta.dir, "..")
const core = resolve(import.meta.dir, "../../core")
const server = resolve(import.meta.dir, "../../server")

/**
 * The point of this package is that React DOM and React Native run it
 * unchanged, so it is bundled for the browser and the result is inspected. A
 * bundling test is the only honest proof: an import list can miss a platform
 * module that one code path reaches, and reading the source cannot see what
 * Effect's runtime reaches for.
 */
describe("platform neutrality", () => {
  test("the whole public surface bundles for the browser with no platform runtime", async () => {
    const build = await bundle("@supercode/remote-client", "browser")

    // The bundle really did cover the surface, rather than an empty stub.
    for (const module of ["anchor-store.ts", "connection.ts", "http.ts", "lifecycle.ts"]) {
      expect(build.inputs.some((input) => input.endsWith(module))).toBe(true)
    }

    // An emptied module still registers as an input, so the check above passes
    // for a file that contributes nothing. The emitted surface is inspected
    // too: each namespace has to exist and export something.
    const surface = (await import(
      `data:text/javascript;base64,${Buffer.from(build.code).toString("base64")}`
    )) as Record<string, Record<string, unknown>>
    for (const name of ["AnchorStore", "Connection", "Http", "Lifecycle"]) {
      expect(surface[name]).toBeDefined()
      expect(Object.keys(surface[name] ?? {}).length).toBeGreaterThan(0)
    }

    // The local runtime must not be reachable: the control plane is a different
    // service, and a client that could reach the agent runtime or a machine's
    // filesystem would be a remote shell rather than a remote control.
    expect(within(build.inputs, core)).toEqual([])
    expect(within(build.inputs, server)).toEqual([])

    // No Expo, no React Native, and no Node or Bun built-in in the module graph.
    expect(build.inputs.filter(isPlatformModule)).toEqual([])

    // And nothing in the emitted code uses a platform global. Reading one behind
    // a guarded feature check is fine and Effect's clock does it (`globalThis.process?.hrtime`,
    // which is absent in a browser); using one is not, so direct access is what
    // this asserts.
    expect(build.code).not.toMatch(/\b(document|window|navigator|Bun)\b/)
    expect(build.code).not.toMatch(/\bprocess\./)
    expect(build.code).not.toContain("node:")
    expect(build.code).not.toContain("require(")
  })
})

async function bundle(specifier: string, target: "browser" | "bun") {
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
        `--target=${target}`,
        "--format=esm",
        "--packages=bundle",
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
    const metadata: { inputs: Record<string, { imports: Array<{ path: string; kind: string; external?: boolean }> }> } =
      await Bun.file(metafile).json()
    const inputs = Object.keys(metadata.inputs).map((file) => resolve(directory, file))
    const code = await Bun.file(join(outdir, "index.js")).text()
    return { inputs, code }
  } finally {
    await rm(temporary, { recursive: true, force: true })
  }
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
