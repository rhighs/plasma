/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { mkdir } from "node:fs/promises"
import path from "node:path"
import { onMount } from "solid-js"
import { escapeTime, TmuxEscapeToast } from "../../src/component/tmux-escape-toast"
import { TuiAppProvider, TuiTerminalEnvironmentProvider } from "../../src/context/runtime"
import { StorageProvider } from "../../src/context/storage"
import { useToast, ToastProvider, type ToastOptions } from "../../src/ui/toast"
import { tmpdir } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"

async function mount(root: string, ms: number | undefined, tmux = true) {
  const state = path.join(root, "state")
  await mkdir(state, { recursive: true })
  const shown: ToastOptions[] = []
  let probes = 0
  function Spy() {
    const toast = useToast()
    onMount(() => {
      const show = toast.show
      toast.show = (opts) => {
        if (opts) shown.push({ duration: 0, ...opts })
        show(opts)
      }
    })
    return null
  }
  const app = await testRender(() => (
    <TestTuiContexts directory={root} paths={{ home: root, state, worktree: root }}>
      <TuiTerminalEnvironmentProvider value={{ platform: "darwin", multiplexer: tmux ? "tmux" : undefined }}>
        <TuiAppProvider value={{ name: "test", version: "test", channel: "test" }}>
          <StorageProvider>
            <ToastProvider>
              <Spy />
              <TmuxEscapeToast
                probe={async () => {
                  probes++
                  return ms
                }}
              />
            </ToastProvider>
          </StorageProvider>
        </TuiAppProvider>
      </TuiTerminalEnvironmentProvider>
    </TestTuiContexts>
  ))
  await Bun.sleep(20)
  return { app, shown, probes: () => probes }
}

test("warns once per tmux escape-time value above 50ms", async () => {
  await using tmp = await tmpdir()
  const first = await mount(tmp.path, 500)
  expect(first.shown).toHaveLength(1)
  expect(first.shown[0]!.variant).toBe("warning")
  expect(first.shown[0]!.message).toContain("500ms")
  expect(first.shown[0]!.message).toContain("set -sg escape-time 10")
  first.app.renderer.destroy()

  const again = await mount(tmp.path, 500)
  expect(again.shown).toHaveLength(0)
  again.app.renderer.destroy()

  const changed = await mount(tmp.path, 300)
  expect(changed.shown).toHaveLength(1)
  changed.app.renderer.destroy()
})

test("stays quiet for a fast escape-time, a failed probe, or outside tmux", async () => {
  await using tmp = await tmpdir()
  for (const [ms, tmux] of [
    [10, true],
    [50, true],
    [undefined, true],
    [500, false],
  ] as const) {
    const run = await mount(tmp.path, ms, tmux)
    expect(run.shown).toHaveLength(0)
    if (!tmux) expect(run.probes()).toBe(0)
    run.app.renderer.destroy()
  }
})

test("the tmux probe gives up quickly when tmux hangs", async () => {
  const dir = path.join((await tmpdir()).path, "bin")
  await mkdir(dir, { recursive: true })
  await Bun.write(path.join(dir, "tmux"), "#!/bin/sh\nsleep 5\n")
  await Bun.$`chmod +x ${path.join(dir, "tmux")}`
  const start = Date.now()
  expect(await escapeTime({ PATH: dir }, 300)).toBeUndefined()
  expect(Date.now() - start).toBeLessThan(2000)
})

test("the tmux probe parses the server option", async () => {
  const dir = path.join((await tmpdir()).path, "bin")
  await mkdir(dir, { recursive: true })
  await Bun.write(path.join(dir, "tmux"), '#!/bin/sh\n[ "$*" = "show -sv escape-time" ] && echo 500\n')
  await Bun.$`chmod +x ${path.join(dir, "tmux")}`
  expect(await escapeTime({ PATH: dir }, 5000)).toBe(500)
})
