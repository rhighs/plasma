import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Global } from "@supercode/util/global"
import type { TuiInput } from "../../src/app"
import type { Config } from "../../src/config"
import { createEventStream, createFetch, type FetchHandler } from "./tui-client"
import { takeDraft } from "../../src/component/prompt/draft-stash"
import { SIDEBAR_MIN_WIDTH, SIDEBAR_WIDTH } from "../../src/component/session-tree"

/**
 * The terminal width that leaves `content` columns beside the session sidebar. Below the
 * sidebar's minimum width the sidebar steps aside and the content gets the whole terminal.
 */
export const terminalFor = (content: number) => (content >= SIDEBAR_MIN_WIDTH ? content + SIDEBAR_WIDTH : content)

/**
 * A frame row as the content area sees it: the session sidebar's columns come off the front.
 * A row without the sidebar's right border in the last of those columns is returned untouched.
 */
export const contentRow = (line: string) => (line[SIDEBAR_WIDTH - 1] === "│" ? line.slice(SIDEBAR_WIDTH) : line)

export async function createAppFixture(
  input: {
    width?: number
    height?: number
    state?: string
    config?: Config.Info
    args?: TuiInput["args"]
    reload?: TuiInput["reload"]
    fetch?: FetchHandler
  } = {},
) {
  // A real TUI process has one app; independent app fixtures must not inherit its module-level home draft.
  takeDraft(undefined)
  const { run } = await import("../../src/app")
  const setup = await createTestRenderer({
    width: input.width ?? 100,
    height: input.height ?? 30,
    useThread: false,
    kittyKeyboard: true,
  })
  setup.renderer.start()
  const ready = Promise.withResolvers<void>()
  const events = createEventStream()
  const calls = createFetch(input.fetch, events)
  const server = Bun.serve({ port: 0, fetch: (request) => calls.fetch(request) })
  const task = Effect.runPromise(
    run({
      app: { name: "test", version: "test", channel: "test" },
      server: { endpoint: { url: server.url.toString() } },
      config: { get: async () => input.config ?? { animations: false }, update: async () => ({}) },
      packages: { prepare: async () => ({ directory: "" }) },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: ready.resolve }),
      args: input.args ?? {},
      reload: input.reload,
      log: () => {},
    }).pipe(
      Effect.provide(input.state ? Global.layerWith({ state: input.state }) : AppNodeBuilder.build(Global.node)),
      Effect.provide(FileSystem.layerNoop({})),
    ),
  )
  return {
    ...setup,
    events,
    ready: ready.promise,
    async [Symbol.asyncDispose]() {
      try {
        if (!setup.renderer.isDestroyed) setup.renderer.destroy()
        await task
      } finally {
        await server.stop()
      }
    },
  }
}
