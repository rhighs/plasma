import path from "node:path"
import { SUPERCODE_CHANNEL } from "./version"

export function databasePath(data: string) {
  const filename =
    process.env.SUPERCODE_DB ??
    (["latest", "dev", "beta", "next", "prod"].includes(SUPERCODE_CHANNEL) ||
    process.env.SUPERCODE_DISABLE_CHANNEL_DB === "1" ||
    process.env.SUPERCODE_DISABLE_CHANNEL_DB === "true"
      ? "supercode.db"
      : `supercode-${SUPERCODE_CHANNEL.replace(/[^a-zA-Z0-9._-]/g, "-")}.db`)
  return filename === ":memory:" ? filename : path.resolve(data, filename)
}
