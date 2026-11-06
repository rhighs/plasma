import { afterEach, describe, expect, test } from "bun:test"
import { mkdtemp, rm, stat, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { clearOwnerRecord, readOwnerRecord, writeOwnerRecord } from "../src/discovery.ts"

const dirs: string[] = []

const tempFile = async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "scb-discovery-"))
  dirs.push(dir)
  return path.join(dir, "bridge.json")
}

afterEach(async () => {
  for (const dir of dirs.splice(0)) await rm(dir, { recursive: true, force: true })
})

describe("owner record", () => {
  test("round-trips a record and keeps it owner-readable only", async () => {
    const file = await tempFile()
    const record = {
      port: 47389,
      controlToken: "a".repeat(64),
      pid: 42,
      location: "/tmp/project",
      updatedAt: "2026-10-15T00:00:00.000Z",
    }
    await writeOwnerRecord(file, record)
    expect(await readOwnerRecord(file)).toEqual(record)
    if (process.platform !== "win32") expect((await stat(file)).mode & 0o777).toBe(0o600)
  })

  test("ignores missing and malformed records", async () => {
    const file = await tempFile()
    expect(await readOwnerRecord(file)).toBeUndefined()
    await writeFile(file, "not json")
    expect(await readOwnerRecord(file)).toBeUndefined()
    await writeFile(file, JSON.stringify({ port: "47389", controlToken: "a".repeat(64), pid: 1 }))
    expect(await readOwnerRecord(file)).toBeUndefined()
    await writeFile(file, JSON.stringify({ port: 47389, controlToken: "short", pid: 1 }))
    expect(await readOwnerRecord(file)).toBeUndefined()
  })

  test("clears only records owned by the same token", async () => {
    const file = await tempFile()
    const record = { port: 1234, controlToken: "b".repeat(64), pid: 7, updatedAt: "" }
    await writeOwnerRecord(file, record)
    await clearOwnerRecord(file, "c".repeat(64))
    expect(await readOwnerRecord(file)).toBeDefined()
    await clearOwnerRecord(file, record.controlToken)
    expect(await readOwnerRecord(file)).toBeUndefined()
  })
})
