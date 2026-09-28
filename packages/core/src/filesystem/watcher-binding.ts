import { createRequire } from "node:module"

declare const SUPERCODE_LIBC: string | undefined

export default function load() {
  const require = createRequire(import.meta.url)
  const libc = typeof SUPERCODE_LIBC === "undefined" ? undefined : SUPERCODE_LIBC
  return require(
    process.env.SUPERCODE_PARCEL_WATCHER_PATH ??
      `@parcel/watcher-${process.platform}-${process.arch}${process.platform === "linux" ? `-${libc || "glibc"}` : ""}`,
  )
}
