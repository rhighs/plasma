#!/usr/bin/env bun

import { lstat, mkdir, rename, rm, symlink, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

export type LinkOptions = {
  readonly root: string
  readonly dir: string
  readonly platform: NodeJS.Platform
}

// Windows shims carry this marker so unlink only ever removes files link wrote.
const SHIM_MARKER = "rem plasma link"

/** Put `plasma` and `plasma-tui` in `dir`, replacing an older link or shim of either. */
export async function link(opts: LinkOptions) {
  await mkdir(opts.dir, { recursive: true })
  return Promise.all(
    entries(opts).map(async (entry) => {
      const dst = path.join(opts.dir, entry.name)
      await requireReplaceable(dst)
      // Write beside the destination, then rename over it, so a running plasma never sees a missing link.
      const tmp = `${dst}.tmp-${process.pid}`
      await rm(tmp, { force: true })
      if (opts.platform === "win32") await writeFile(tmp, shim(entry.target))
      if (opts.platform !== "win32") await symlink(entry.target, tmp)
      await rename(tmp, dst)
      return { path: dst, target: entry.target }
    }),
  )
}

/** Remove the links or shims that `link` writes; anything else at those paths stays. */
export async function unlink(opts: LinkOptions) {
  const removed = await Promise.all(
    entries(opts).map(async (entry) => {
      const dst = path.join(opts.dir, entry.name)
      if (!(await ours(dst))) return
      await rm(dst)
      return dst
    }),
  )
  return removed.filter((file) => file !== undefined)
}

export function entries(opts: LinkOptions) {
  const join = opts.platform === "win32" ? path.win32.join : path.posix.join
  if (opts.platform === "win32")
    return [
      { name: "plasma.cmd", target: join(opts.root, "bin", "plasma.cmd") },
      { name: "plasma-tui.cmd", target: join(opts.root, "packages", "cli", "dist", "plasma-tui.exe") },
    ]
  return [
    { name: "plasma", target: join(opts.root, "bin", "plasma") },
    { name: "plasma-tui", target: join(opts.root, "packages", "cli", "dist", "plasma-tui") },
  ]
}

export function shim(target: string) {
  return `@echo off\r\n${SHIM_MARKER}\r\n"${target}" %*\r\nexit /b %ERRORLEVEL%\r\n`
}

async function ours(file: string) {
  const info = await lstat(file).catch(() => undefined)
  if (!info) return false
  if (info.isSymbolicLink()) return true
  if (!info.isFile()) return false
  return (await Bun.file(file).text()).includes(SHIM_MARKER)
}

async function requireReplaceable(file: string) {
  if (await ours(file)) return
  if (!(await lstat(file).catch(() => undefined))) return
  throw new Error(`${file} exists and was not written by plasma's link; move it away and rerun`)
}

if (import.meta.main) {
  const cmd = process.argv[2]
  const opts = {
    root: path.resolve(import.meta.dirname, "..", "..", ".."),
    dir: process.env.PLASMA_BIN_DIR || path.join(os.homedir(), ".local", "bin"),
    platform: process.platform,
  }
  if (cmd === "link") for (const item of await link(opts)) console.log(`${item.path} -> ${item.target}`)
  if (cmd === "unlink") for (const file of await unlink(opts)) console.log(`removed ${file}`)
  if (cmd !== "link" && cmd !== "unlink") {
    console.error("usage: link.ts link|unlink")
    process.exit(2)
  }
}
