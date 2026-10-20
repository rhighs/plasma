import { expect, test } from "bun:test"
import { mkdtemp, readFile, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { parse } from "jsonc-parser"
import { write } from "../src/commands/handlers/csp/add"

test("csp config edits add and remove a provider and keep the rest of the file", async () => {
  const file = path.join(await mkdtemp(path.join(tmpdir(), "csp-")), "supercode.json")
  await writeFile(file, '{\n  // keep\n  "model": "a/b"\n}\n')
  await write(file, "notes", { command: ["bun", "run", "notes.ts"], required: true })
  const added = await readFile(file, "utf8")
  expect(added).toContain("// keep")
  expect(parse(added)).toEqual({
    model: "a/b",
    csp: { providers: { notes: { command: ["bun", "run", "notes.ts"], required: true } } },
  })
  await write(file, "notes", undefined)
  expect(parse(await readFile(file, "utf8")).csp.providers).toEqual({})
})
