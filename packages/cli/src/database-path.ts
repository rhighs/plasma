import path from "node:path"
import { PLASMA_CHANNEL } from "./version"

export function databasePath(data: string) {
  const filename =
    process.env.PLASMA_DB ??
    (["latest", "dev", "beta", "next", "prod"].includes(PLASMA_CHANNEL) ||
    process.env.PLASMA_DISABLE_CHANNEL_DB === "1" ||
    process.env.PLASMA_DISABLE_CHANNEL_DB === "true"
      ? "plasma.db"
      : `plasma-${PLASMA_CHANNEL.replace(/[^a-zA-Z0-9._-]/g, "-")}.db`)
  return filename === ":memory:" ? filename : path.resolve(data, filename)
}
