import { expect, test } from "bun:test"
import { mkdtemp, readFile, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { parse } from "jsonc-parser"
import { write } from "../src/commands/handlers/aclp/add"
import { row } from "../src/commands/handlers/aclp/list"
import { isolatedEnv } from "./fixture/environment"

test("aclp config edits add and remove a provider and keep the rest of the file", async () => {
  const file = path.join(await mkdtemp(path.join(tmpdir(), "aclp-")), "plasma.json")
  await writeFile(file, '{\n  // keep\n  "model": "a/b"\n}\n')
  await write(file, "notes", { command: ["bun", "run", "notes.ts"], required: true })
  const added = await readFile(file, "utf8")
  expect(added).toContain("// keep")
  expect(parse(added)).toEqual({
    model: "a/b",
    aclp: { providers: { notes: { command: ["bun", "run", "notes.ts"], required: true } } },
  })
  await write(file, "notes", undefined)
  expect(parse(await readFile(file, "utf8")).aclp.providers).toEqual({})
})

test("aclp add records events and input fields and list shows the offered profiles", async () => {
  const root = await mkdtemp(path.join(tmpdir(), "aclp-cli-"))
  const run = async (args: string[]) => {
    const child = Bun.spawn([process.execPath, "run", "src/index.ts", "aclp", ...args], {
      cwd: path.join(import.meta.dir, ".."),
      env: isolatedEnv(root),
      stdin: "ignore",
      stdout: "pipe",
      stderr: "pipe",
    })
    const [out, err, code] = await Promise.all([
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
      child.exited,
    ])
    expect(err).toBe("")
    expect(code).toBe(0)
    return out
  }
  await run([
    "add",
    "nevermem",
    "--global",
    "--event",
    "message.received",
    "--event",
    "tool.completed",
    "--input-field",
    "tool_name",
    "--",
    "/opt/nevermem",
    "aclp",
    "serve",
  ])
  const file = path.join(root, "config", "plasma.json")
  expect(parse(await readFile(file, "utf8")).aclp.providers.nevermem).toEqual({
    command: ["/opt/nevermem", "aclp", "serve"],
    events: ["message.received", "tool.completed"],
    input_fields: ["tool_name"],
  })
  const out = await run(["list"])
  expect(out).toContain("nevermem")
  expect(out).toContain("profiles: changes-v1, events-v1")
  expect(out).toContain("events: message.received, tool.completed")
  expect(out).toContain("fields: tool_name")
}, 30_000)

test("aclp list offers only changes-v1 to a provider without events", () => {
  expect(row("notes", { command: ["bun", "notes.ts"] }, 5)).toBe("✓ notes  bun notes.ts  profiles: changes-v1")
})
