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

type Mod = (cfg: object) => Promise<unknown>
type Planned = {
  readonly mods: {
    readonly ios: { readonly infoPlist: Mod }
    readonly android: { readonly manifest: Mod }
  }
}
const withReleaseOrigin = require("../plugins/with-release-origin.cjs") as (cfg: object) => Planned

async function withControlURL<T>(value: string, fn: () => Promise<T>) {
  const prev = process.env.EXPO_PUBLIC_CONTROL_URL
  process.env.EXPO_PUBLIC_CONTROL_URL = value
  try {
    return await fn()
  } finally {
    if (prev === undefined) delete process.env.EXPO_PUBLIC_CONTROL_URL
    else process.env.EXPO_PUBLIC_CONTROL_URL = prev
  }
}

test("iOS and Android prebuild refuse a missing or unsafe control URL and disable cleartext", async () => {
  const planned = withReleaseOrigin({ name: "x", slug: "x" })
  const ios = (plist: object) => planned.mods.ios.infoPlist({ modResults: plist, modRequest: {}, name: "x", slug: "x" })
  const android = (application: object) =>
    planned.mods.android.manifest({
      modResults: { manifest: { application: [application] } },
      modRequest: {},
      name: "x",
      slug: "x",
    })

  for (const value of ["", "http://remote.example.test", "https://127.0.0.1"]) {
    await withControlURL(value, async () => {
      await expect(ios({})).rejects.toThrow()
      await expect(android({ $: { "android:name": ".MainApplication" } })).rejects.toThrow()
    })
  }

  const plist: Record<string, unknown> = {}
  const application = { $: { "android:name": ".MainApplication" } as Record<string, string> }
  await withControlURL("https://remote.example.test", async () => {
    await ios(plist)
    await android(application)
  })
  expect(plist.NSAppTransportSecurity).toEqual({ NSAllowsArbitraryLoads: false })
  expect(application.$["android:usesCleartextTraffic"]).toBe("false")
})

test("native config module has no loopback fallback and fails closed without a control URL", async () => {
  const load = (tag: string): Promise<{ readonly controlPlaneURL: string }> => import(`../src/client/config.js?${tag}`)
  await withControlURL("", async () => {
    await expect(load("unset")).rejects.toThrow()
  })
  await withControlURL("http://127.0.0.1:3000", async () => {
    await expect(load("loopback")).rejects.toThrow()
  })
  await withControlURL("https://remote.example.test/", async () => {
    const mod = await load("ok")
    expect(mod.controlPlaneURL).toBe("https://remote.example.test")
  })
  expect(await readFile(path.join(import.meta.dir, "../src/client/config.ts"), "utf8")).not.toContain("127.0.0.1")
})

test("Expo config keeps rotation and keyboard resize available for phone and tablet", async () => {
  const app = JSON.parse(await readFile(path.join(import.meta.dir, "../app.json"), "utf8")) as {
    readonly expo: { readonly orientation: string; readonly android: { readonly softwareKeyboardLayoutMode: string } }
  }
  expect(app.expo.orientation).toBe("default")
  expect(app.expo.android.softwareKeyboardLayoutMode).toBe("resize")
})

test("Expo config replaces the cleartext plugin with the release-origin preflight", async () => {
  const app = await readFile(path.join(import.meta.dir, "../app.json"), "utf8")

  expect(app).toContain("./plugins/with-release-origin.cjs")
  expect(app).not.toContain("with-cleartext-traffic")
})
