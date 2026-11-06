import { mkdir, readFile, rm, writeFile } from "node:fs/promises"
import path from "node:path"

const isRecord = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object"

export type OwnerRecord = {
  readonly port: number
  readonly controlToken: string
  readonly pid: number
  readonly location?: string
  readonly updatedAt: string
}

export async function readOwnerRecord(file: string): Promise<OwnerRecord | undefined> {
  const raw = await readFile(file, "utf8").catch(() => undefined)
  if (raw === undefined) return undefined
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  } catch {
    return undefined
  }
  if (!isRecord(parsed)) return undefined
  const record = parsed
  const port = record.port
  if (typeof port !== "number" || !Number.isInteger(port) || port <= 0 || port >= 65_536) return undefined
  if (typeof record.controlToken !== "string" || record.controlToken.length < 32) return undefined
  if (typeof record.pid !== "number") return undefined
  return {
    port,
    controlToken: record.controlToken,
    pid: record.pid,
    ...(typeof record.location === "string" ? { location: record.location } : {}),
    updatedAt: typeof record.updatedAt === "string" ? record.updatedAt : "",
  }
}

export async function writeOwnerRecord(file: string, record: OwnerRecord): Promise<void> {
  await mkdir(path.dirname(file), { recursive: true })
  await writeFile(file, `${JSON.stringify(record, null, 2)}\n`, { mode: 0o600 })
}

/** Removes the record only while it still belongs to this owner (control token match). */
export async function clearOwnerRecord(file: string, controlToken: string): Promise<void> {
  const current = await readOwnerRecord(file)
  if (current?.controlToken !== controlToken) return
  await rm(file, { force: true })
}
