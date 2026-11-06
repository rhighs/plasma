import { createRequire } from "node:module"

declare const PLASMA_LIBC: string | undefined

export default function load() {
  const require = createRequire(import.meta.url)
  const libc = typeof PLASMA_LIBC === "undefined" ? undefined : PLASMA_LIBC
  return require(
    process.env.PLASMA_PARCEL_WATCHER_PATH ??
      `@parcel/watcher-${process.platform}-${process.arch}${process.platform === "linux" ? `-${libc || "glibc"}` : ""}`,
  )
}
