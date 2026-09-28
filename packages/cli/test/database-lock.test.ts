import { expect, test } from "bun:test"
import { Flock } from "@supercode/util/flock"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"

test("a second server refuses to open a database another server owns", async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-db-lock-"))
  const db = path.join(root, "shared.db")
  const lease = await Flock.acquire(db, { dir: path.join(root, "state", "supercode", "locks"), staleMs: 10_000 })
  try {
    const child = Bun.spawn(
      [process.execPath, "run", path.join(import.meta.dir, "../src/index.ts"), "serve", "--port", "0"],
      {
        cwd: path.join(import.meta.dir, ".."),
        env: {
          ...process.env,
          SUPERCODE_DB: db,
          SUPERCODE_PASSWORD: "test",
          XDG_DATA_HOME: path.join(root, "data"),
          XDG_CONFIG_HOME: path.join(root, "config"),
          XDG_CACHE_HOME: path.join(root, "cache"),
          XDG_STATE_HOME: path.join(root, "state"),
        },
        stdout: "pipe",
        stderr: "pipe",
      },
    )
    const [stdout, stderr, exitCode] = await Promise.all([
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
      child.exited,
    ])

    expect(exitCode).not.toBe(0)
    expect(stdout).not.toContain("server listening")
    expect(stderr).toContain(`Another supercode server is already using ${db}`)
    expect(await fs.exists(db)).toBe(false)
  } finally {
    await lease.release()
    await fs.rm(root, { recursive: true, force: true })
  }
}, 40_000)
