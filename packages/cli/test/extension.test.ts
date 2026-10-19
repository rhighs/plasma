import { describe, expect, test } from "bun:test"
import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"

describe("extension command", () => {
  test("runs the local lifecycle and denies activation without grants", async () => {
    const root = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-extension-"))
    const env = {
      XDG_DATA_HOME: path.join(root, "data"),
      XDG_CONFIG_HOME: path.join(root, "config"),
      XDG_CACHE_HOME: path.join(root, "cache"),
      XDG_STATE_HOME: path.join(root, "state"),
      SUPERCODE_TEST_HOME: root,
    }
    try {
      const src = path.join(root, "src", "demo")
      await fs.mkdir(src, { recursive: true })
      await Bun.write(
        path.join(src, "supercode-extension.json"),
        JSON.stringify({ id: "acme.demo", name: "Demo", version: "1.0.0", permissions: ["network"] }),
      )
      const index = path.join(root, "index.json")
      await Bun.write(index, JSON.stringify({ extensions: [{ id: "acme.demo", path: "src/demo" }] }))

      const offered = await cli(["extension", "list", "--index", index], env)
      expect(offered.stdout).toContain("available  acme.demo  1.0.0  network")

      const installed = await cli(["extension", "install", "acme.demo", "--index", index], env)
      expect({ code: installed.exitCode, out: installed.stdout }).toEqual({
        code: 0,
        out: "Installed acme.demo 1.0.0\n",
      })
      expect((await cli(["extension", "list"], env)).stdout).toContain("disabled")

      await cli(["extension", "enable", "acme.demo"], env)
      expect((await cli(["extension", "list"], env)).stdout).toContain("needs-grant")

      expect((await cli(["extension", "grant", "acme.demo", "shell"], env)).exitCode).not.toBe(0)
      expect((await cli(["extension", "grant", "acme.demo", "root"], env)).exitCode).not.toBe(0)
      expect((await cli(["extension", "list"], env)).stdout).toContain("needs-grant")

      await cli(["extension", "grant", "acme.demo", "network"], env)
      expect((await cli(["extension", "list"], env)).stdout).toContain("active")

      await cli(["extension", "revoke", "acme.demo", "network"], env)
      expect((await cli(["extension", "list"], env)).stdout).toContain("needs-grant")

      expect((await cli(["extension", "uninstall", "acme.demo"], env)).exitCode).toBe(0)
      expect((await cli(["extension", "list"], env)).stdout).toBe("No extensions\n")
      expect((await cli(["extension", "enable", "acme.demo"], env)).exitCode).not.toBe(0)
    } finally {
      await fs.rm(root, { recursive: true, force: true })
    }
  })
})

async function cli(args: string[], env: Record<string, string>) {
  const child = Bun.spawn([process.execPath, "run", path.join(import.meta.dir, "../src/index.ts"), ...args], {
    cwd: path.join(import.meta.dir, ".."),
    env: { ...process.env, ...env },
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
