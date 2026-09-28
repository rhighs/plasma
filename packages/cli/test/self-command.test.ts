import { expect, test } from "bun:test"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { selfCommand } from "../src/util/process"

test("a server started from source boots outside the CLI package directory", async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-self-command-"))
  const cli = path.join(import.meta.dir, "..")
  const [command, ...args] = selfCommand(path.join(cli, "src/index.ts"))
  expect(args[0]).toBe(`--config=${path.join(cli, "bunfig.toml")}`)
  const child = Bun.spawn([command, ...args, "serve", "--port", "0"], {
    cwd: root,
    env: {
      ...process.env,
      SUPERCODE_PASSWORD: "test",
      XDG_DATA_HOME: path.join(root, "data"),
      XDG_CONFIG_HOME: path.join(root, "config"),
      XDG_CACHE_HOME: path.join(root, "cache"),
      XDG_STATE_HOME: path.join(root, "state"),
    },
    stdout: "pipe",
    stderr: "pipe",
  })
  try {
    const reader = child.stdout.getReader()
    const decoder = new TextDecoder()
    let output = ""
    while (!output.includes("server listening")) {
      const chunk = await reader.read()
      if (chunk.done) break
      output += decoder.decode(chunk.value)
    }
    if (!output.includes("server listening")) {
      child.kill()
      throw new Error(await new Response(child.stderr).text())
    }
  } finally {
    child.kill()
    await child.exited
    await fs.rm(root, { recursive: true, force: true })
  }
}, 30_000)
