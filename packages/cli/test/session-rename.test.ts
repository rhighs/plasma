import { expect, test } from "bun:test"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { isolatedEnv } from "./fixture/environment"

function run(args: string[], env: Record<string, string | undefined>) {
  const child = Bun.spawn([process.execPath, "run", "src/index.ts", ...args], {
    cwd: path.join(import.meta.dir, ".."),
    env,
    stdin: "ignore",
    stdout: "pipe",
    stderr: "pipe",
  })
  return Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited])
}

test("session rename updates the title on a private server", async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-session-rename-"))
  const env = isolatedEnv(root)
  const sessionID = "ses_rename_test"
  const file = path.join(root, "session.json")
  await fs.writeFile(
    file,
    JSON.stringify({
      info: {
        id: sessionID,
        projectID: "global",
        cost: 0,
        tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
        time: { created: 1, updated: 2 },
        title: "Original title",
        location: { directory: root },
      },
      messages: [{ id: "msg_first", type: "user", text: "First", time: { created: 1 } }],
    }),
  )

  try {
    const [, importError, importExit] = await run(
      ["session", "import", file, "--directory", root, "--standalone"],
      env,
    )
    expect(importError).toBe("")
    expect(importExit).toBe(0)

    const [stdout, stderr, exitCode] = await run(["session", "rename", sessionID, "  Renamed  ", "--standalone"], env)
    expect(stderr).toBe("")
    expect(exitCode).toBe(0)
    expect(stdout).toBe(`Session ${sessionID} renamed to Renamed${os.EOL}`)

    const [exported, , exportExit] = await run(["session", "export", sessionID, "--standalone"], env)
    expect(exportExit).toBe(0)
    expect(JSON.parse(exported).info.title).toBe("Renamed")

    const [, emptyError, emptyExit] = await run(["session", "rename", sessionID, "   ", "--standalone"], env)
    expect(emptyExit).toBe(1)
    expect(emptyError).toBe(`Session title cannot be empty${os.EOL}`)
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
}, 60_000)
