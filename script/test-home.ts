import fs from "node:fs"
import os from "node:os"
import path from "node:path"

if (!process.env.SUPERCODE_TEST_HOME) {
  const home = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "supercode-test-home-")))
  Object.assign(process.env, {
    HOME: home,
    SUPERCODE_TEST_HOME: home,
    XDG_CONFIG_HOME: path.join(home, ".config"),
    XDG_DATA_HOME: path.join(home, ".local", "share"),
    XDG_CACHE_HOME: path.join(home, ".cache"),
    XDG_STATE_HOME: path.join(home, ".local", "state"),
  })
  process.on("exit", () => fs.rmSync(home, { recursive: true, force: true }))
}
