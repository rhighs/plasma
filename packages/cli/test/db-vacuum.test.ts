import { Database } from "bun:sqlite"
import { afterEach, beforeEach, expect, test } from "bun:test"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { isolatedEnv } from "./fixture/environment"

let root: string
let file: string

beforeEach(async () => {
  root = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-db-vacuum-"))
  file = path.join(root, "supercode.db")
  const db = new Database(file, { create: true })
  db.run("PRAGMA journal_mode = WAL")
  db.run("CREATE TABLE kept (value TEXT)")
  db.run("INSERT INTO kept VALUES ('survives')")
  db.run("CREATE TABLE removed (data BLOB)")
  db.run(
    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 8) INSERT INTO removed SELECT randomblob(1048576) FROM n",
  )
  db.run("DELETE FROM removed")
  db.close()
})

afterEach(async () => {
  await fs.rm(root, { recursive: true, force: true })
})

test("db vacuum reclaims free pages and keeps the data", async () => {
  const before = Bun.file(file).size
  const result = await cli(["db", "vacuum"])

  expect({ exitCode: result.exitCode, stderr: result.stderr }).toEqual({ exitCode: 0, stderr: "" })
  expect(result.stdout).toContain(`Vacuumed ${file}`)
  expect(before).toBeGreaterThan(8 * 1024 * 1024)
  expect(Bun.file(file).size).toBeLessThan(1024 * 1024)
  const db = new Database(file, { readonly: true })
  expect(db.query("SELECT value FROM kept").all()).toEqual([{ value: "survives" }])
  db.close()
}, 30_000)

test("db vacuum refuses while another process has the database open", async () => {
  const open = new Database(file)
  open.query("SELECT count(*) FROM kept").get()
  const before = Bun.file(file).size
  try {
    const result = await cli(["db", "vacuum"])

    expect(result.exitCode).toBe(1)
    expect(result.stderr).toContain("in use by a running server or TUI")
    expect(Bun.file(file).size).toBe(before)
  } finally {
    open.close()
  }
}, 30_000)

async function cli(args: string[]) {
  const child = Bun.spawn([process.execPath, "run", path.join(import.meta.dir, "../src/index.ts"), ...args], {
    cwd: path.join(import.meta.dir, ".."),
    env: isolatedEnv(root, { SUPERCODE_DB: file }),
    stdout: "pipe",
    stderr: "pipe",
  })
  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ])
  return { stdout, stderr, exitCode }
}
