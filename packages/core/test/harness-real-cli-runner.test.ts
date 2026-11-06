import { expect, test } from "bun:test"
import path from "node:path"
import { environment } from "../script/test-harness-real-cli"

test("real CLI runner isolates home, temporary, and runtime roots", () => {
  const home = path.join(process.cwd(), ".harness-real-cli-home")
  const temporary = path.join(home, "tmp")
  const runtime = path.join(home, "runtime")
  const inherited = {
    PATH: "test-path",
    HOME: "/normal/home",
    USERPROFILE: "Z:\\Users\\operator",
    HOMEDRIVE: "Z:",
    HOMEPATH: "\\Users\\operator",
    TEMP: "Z:\\Users\\operator\\AppData\\Local\\Temp",
    TMP: "Z:\\Users\\operator\\AppData\\Local\\Temp",
    TMPDIR: "/normal/tmp",
    XDG_RUNTIME_DIR: "/normal/runtime",
  }
  const value = environment(
    {
      provider: "codex",
      executable: "/server/private/codex",
      profile: "/server/private/profile",
      project: "/server/private/project",
      timeout: 120_000,
      home,
      temporary,
      runtime,
    },
    inherited,
  )

  expect(value.HOME).toBe(home)
  expect(value.USERPROFILE).toBe(home)
  expect(value.TEMP).toBe(temporary)
  expect(value.TMP).toBe(temporary)
  expect(value.TMPDIR).toBe(temporary)
  expect(value.XDG_RUNTIME_DIR).toBe(runtime)
  if (process.platform !== "win32") {
    expect(value.HOMEDRIVE).toBeUndefined()
    expect(value.HOMEPATH).toBeUndefined()
    return
  }
  expect(value.HOMEDRIVE).not.toBe(inherited.HOMEDRIVE)
  expect(value.HOMEPATH).not.toBe(inherited.HOMEPATH)
  expect(path.resolve(`${value.HOMEDRIVE}${value.HOMEPATH}`)).toBe(path.resolve(home))
})
