import { expect, test } from "bun:test"
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { discoverPluginTargets, localPluginDirectories, mergePluginTargets } from "../src/discovery"

test("deduplicates equivalent local plugin targets while retaining the final source", () => {
  const directory = "/project"
  const discovered = { entry: "/project/.plasma/plugins/example", install: true, optional: true }
  const server = { entry: "./.plasma/plugins/example", install: false, optional: true }

  expect(mergePluginTargets([discovered, server], directory)).toEqual([server])
})

test("preserves the first target position when a later source overrides it", () => {
  const first = { entry: "example", install: true, optional: true }
  const other = { entry: "other", install: true, optional: true }
  const configured = { entry: { package: "example", options: { enabled: true } }, install: true, optional: false }

  expect(mergePluginTargets([first, other, configured], "/project")).toEqual([configured, other])
})

test("discovers local plugin directories up from the working directory", async () => {
  await using fixture = await directory()
  const plugin = path.join(fixture.path, ".plasma", "plugins", "example")
  await mkdir(path.join(fixture.path, ".git"), { recursive: true })
  await mkdir(plugin, { recursive: true })
  await writeFile(path.join(plugin, "index.ts"), "export default {}")
  await writeFile(path.join(plugin, "package.json"), JSON.stringify({ name: "example" }))

  const directories = await localPluginDirectories(path.join(fixture.path, "src"), fixture.path)
  expect(await discoverPluginTargets(directories)).toEqual([plugin])
})

test("ignores missing plugin directories and non-directory entries", async () => {
  await using fixture = await directory()
  const plugins = path.join(fixture.path, ".plasma", "plugins")
  await mkdir(plugins, { recursive: true })
  await writeFile(path.join(plugins, "notes.md"), "not a plugin")

  expect(await discoverPluginTargets([plugins, path.join(fixture.path, "missing")])).toEqual([])
})

async function directory() {
  const created = await mkdtemp(path.join(os.tmpdir(), "plasma-plugin-discovery-"))
  return {
    path: created,
    async [Symbol.asyncDispose]() {
      await rm(created, { recursive: true, force: true })
    },
  }
}
