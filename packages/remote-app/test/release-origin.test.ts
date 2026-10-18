import { expect, test } from "bun:test"
import { readFile } from "node:fs/promises"
import { createRequire } from "node:module"
import path from "node:path"
import { nativeControlPlaneOrigin } from "../src/client/origin.js"

const require = createRequire(import.meta.url)
const plugin = require("../plugins/with-release-origin.cjs") as {
  readonly releaseOrigin: (value: string) => string
}

test("Android release preflight and native bearer transport accept the same origin", () => {
  expect(plugin.releaseOrigin("https://remote.example.test/")).toBe(
    nativeControlPlaneOrigin("https://remote.example.test/"),
  )
})

test("Android release preflight and native bearer transport reject the same unsafe origins", () => {
  for (const value of [
    "",
    "http://remote.example.test",
    "https://user:password@remote.example.test",
    "https://remote.example.test/remote.html",
    "https://remote.example.test/?next=/remote.html",
    "https://remote.example.test/#run=run_123",
    "https://localhost.",
    "https://127.0.0.1",
    "https://[::1]",
    "https://[::ffff:127.0.0.1]",
    "https://[::ffff:7f00:1]",
  ]) {
    expect(() => plugin.releaseOrigin(value)).toThrow()
    expect(() => nativeControlPlaneOrigin(value)).toThrow()
  }
})

test("Expo config replaces the cleartext plugin with the release-origin preflight", async () => {
  const app = await readFile(path.join(import.meta.dir, "../app.json"), "utf8")

  expect(app).toContain("./plugins/with-release-origin.cjs")
  expect(app).not.toContain("with-cleartext-traffic")
})
