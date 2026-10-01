import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

test("a plugin install that never finishes does not keep the main view off screen", async () => {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 30, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const calls = createFetch(undefined, createEventStream())
  const server = Bun.serve({ port: 0, idleTimeout: 0, fetch: (request) => calls.fetch(request) })
  const { run } = await import("../src/app")
  const task = Effect.runPromise(
    run({
      app: { name: "test", version: "test", channel: "test" },
      server: { endpoint: { url: server.url.toString() } },
      config: { get: async () => ({ animations: false, plugins: ["hanging-plugin"] }), update: async () => ({}) },
      // The package manager never answers, like an npm registry behind a blackhole route.
      packages: { prepare: () => new Promise(() => {}) },
      args: {},
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  try {
    // The home prompt mounts while the plugin keeps loading, and the wait stays visible.
    const frame = await setup.waitForFrame(
      (frame) => frame.includes("loading plugins") && frame.includes("─".repeat(20)),
      { maxPasses: 600 },
    )
    expect(frame).toContain("loading plugins")
    // Exiting does not wait forever for the hung install either.
    const exiting = Date.now()
    setup.renderer.destroy()
    await task
    expect(Date.now() - exiting).toBeLessThan(5_000)
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
}, 20_000)

test("a server that never answers the startup request fails startup with a reason", async () => {
  await using state = await tmpdir()
  const server = Bun.serve({ port: 0, idleTimeout: 0, fetch: () => new Promise<Response>(() => {}) })
  const { run } = await import("../src/app")
  const started = Date.now()
  try {
    const result = await Effect.runPromise(
      run({
        app: { name: "test", version: "test", channel: "test" },
        server: { endpoint: { url: server.url.toString() } },
        config: { get: async () => ({}), update: async () => ({}) },
        packages: { prepare: async () => ({ directory: "" }) },
        args: {},
        log: () => {},
      }).pipe(
        Effect.provide(Global.layerWith({ state: state.path })),
        Effect.provide(FileSystem.layerNoop({})),
        Effect.flip,
      ),
    )
    expect(result).toBeInstanceOf(Error)
    expect(String(result)).toContain("did not return the working directory")
    expect(Date.now() - started).toBeLessThan(15_000)
  } finally {
    await server.stop(true)
  }
}, 20_000)
