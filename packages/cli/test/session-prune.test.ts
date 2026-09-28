import { Database } from "bun:sqlite"
import { expect, test } from "bun:test"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { isolatedEnv } from "./fixture/environment"

const DAY = 24 * 60 * 60 * 1000

test("session prune deletes only sessions past the age limit, archived-only when asked", async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-session-prune-"))
  const project = path.join(root, "project")
  const database = path.join(root, "supercode.db")
  await fs.mkdir(project)
  try {
    const now = Date.now()
    const sessions = {
      ses_prune_old_archived: { updated: now - 40 * DAY, archived: now - 35 * DAY },
      ses_prune_new_archived: { updated: now - 2 * DAY, archived: now - DAY },
      ses_prune_old_active: { updated: now - 40 * DAY, archived: undefined },
    }
    for (const [id, time] of Object.entries(sessions)) {
      const file = path.join(root, `${id}.json`)
      await Bun.write(file, JSON.stringify(transfer(id, time.archived)))
      const imported = await cli(root, database, ["session", "import", file, "--directory", project, "--standalone"])
      expect(imported.stdout).toContain(`Imported session: ${id}`)
    }
    // Import stamps the import time as the last update; age the sessions as a long-running history would.
    const db = new Database(database)
    for (const [id, time] of Object.entries(sessions))
      db.query("UPDATE session_v2 SET time_updated = ? WHERE id = ?").run(time.updated, id)
    db.close()

    const dryRun = await cli(root, database, [
      "session",
      "prune",
      "--archived",
      "--older-than",
      "30",
      "--dry-run",
      "--standalone",
    ])
    expect(dryRun.exitCode).toBe(0)
    expect(dryRun.stdout).toContain("ses_prune_old_archived")
    expect(dryRun.stdout).not.toContain("ses_prune_new_archived")
    expect(dryRun.stdout).not.toContain("ses_prune_old_active")
    expect(dryRun.stdout).toContain("Would delete 1 session (dry run)")
    expect(ids(database)).toEqual(["ses_prune_new_archived", "ses_prune_old_active", "ses_prune_old_archived"])

    const pruned = await cli(root, database, ["session", "prune", "--archived", "--older-than", "30", "--standalone"])
    expect(pruned.exitCode).toBe(0)
    expect(pruned.stdout).toContain("Deleted 1 session")
    expect(ids(database)).toEqual(["ses_prune_new_archived", "ses_prune_old_active"])

    const all = await cli(root, database, ["session", "prune", "--older-than", "30", "--standalone"])
    expect(all.stdout).toContain("ses_prune_old_active")
    expect(ids(database)).toEqual(["ses_prune_new_archived"])
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
}, 120_000)

function transfer(id: string, archived: number | undefined) {
  return {
    info: {
      id,
      projectID: "global",
      cost: 0,
      tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      time: { created: 1, updated: 2, ...(archived === undefined ? {} : { archived }) },
      title: id,
      location: { directory: "/project" },
    },
    messages: [{ id: `msg_${id}`, type: "user", text: "hello", time: { created: 1 } }],
  }
}

function ids(database: string) {
  const db = new Database(database, { readonly: true })
  const rows = db.query("SELECT id FROM session_v2 ORDER BY id").all() as { id: string }[]
  db.close()
  return rows.map((row) => row.id)
}

async function cli(root: string, database: string, args: string[]) {
  const child = Bun.spawn([process.execPath, "run", path.join(import.meta.dir, "../src/index.ts"), ...args], {
    cwd: path.join(import.meta.dir, ".."),
    env: isolatedEnv(root, { SUPERCODE_DB: database }),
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
