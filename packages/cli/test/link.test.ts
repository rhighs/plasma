import { expect, test } from "bun:test"
import { lstat, mkdtemp, readlink, rm, symlink } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { link, shim, unlink } from "../script/link"

test("link replaces an older plasma link and adds plasma-tui", async () => {
  await using tmp = await fixture()
  const dir = path.join(tmp.path, "bin")
  const opts = { root: path.join(tmp.path, "repo"), dir, platform: "darwin" as const }
  await Bun.write(path.join(dir, ".keep"), "")
  await symlink(path.join(tmp.path, "old-checkout/bin/plasma"), path.join(dir, "plasma"))
  await link(opts)
  await link(opts)
  expect(await readlink(path.join(dir, "plasma"))).toBe(path.join(opts.root, "bin/plasma"))
  expect(await readlink(path.join(dir, "plasma-tui"))).toBe(path.join(opts.root, "packages/cli/dist/plasma-tui"))
  expect(await unlink(opts)).toEqual([path.join(dir, "plasma"), path.join(dir, "plasma-tui")])
  expect(await lstat(path.join(dir, "plasma")).catch(() => undefined)).toBeUndefined()
  expect(await lstat(path.join(dir, "plasma-tui")).catch(() => undefined)).toBeUndefined()
  expect(await unlink(opts)).toEqual([])
})

test("link refuses to overwrite a file it did not write", async () => {
  await using tmp = await fixture()
  const dir = path.join(tmp.path, "bin")
  await Bun.write(path.join(dir, "plasma"), "#!/bin/sh\necho someone else\n")
  const opts = { root: path.join(tmp.path, "repo"), dir, platform: "linux" as const }
  await expect(link(opts)).rejects.toThrow("was not written by plasma's link")
  expect(await unlink(opts)).toEqual([])
  expect(await Bun.file(path.join(dir, "plasma")).text()).toContain("someone else")
})

test("windows gets .cmd shims that unlink removes and nothing else", async () => {
  await using tmp = await fixture()
  const dir = path.join(tmp.path, "bin")
  const root = "C:\\src\\plasma"
  const opts = { root, dir, platform: "win32" as const }
  await Bun.write(path.join(dir, "plasma.cmd"), shim("C:\\old\\bin\\plasma.cmd"))
  await Bun.write(path.join(dir, "other.cmd"), "@echo off\r\n")
  await link(opts)
  expect(await Bun.file(path.join(dir, "plasma.cmd")).text()).toBe(shim(`${root}\\bin\\plasma.cmd`))
  expect(await Bun.file(path.join(dir, "plasma-tui.cmd")).text()).toContain(
    `"${root}\\packages\\cli\\dist\\plasma-tui.exe" %*`,
  )
  expect(await unlink(opts)).toEqual([path.join(dir, "plasma.cmd"), path.join(dir, "plasma-tui.cmd")])
  expect(await Bun.file(path.join(dir, "other.cmd")).exists()).toBe(true)
})

async function fixture() {
  const dir = await mkdtemp(path.join(os.tmpdir(), "plasma-link-"))
  return {
    path: dir,
    async [Symbol.asyncDispose]() {
      await rm(dir, { recursive: true, force: true })
    },
  }
}
