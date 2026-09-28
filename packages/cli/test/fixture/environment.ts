import path from "node:path"

export function isolatedEnv(root: string, overrides: Record<string, string | undefined> = {}) {
  return {
    ...process.env,
    HOME: root,
    SUPERCODE_CLI_CONFIG_CONTENT: undefined,
    SUPERCODE_CONFIG_CONTENT: "{}",
    SUPERCODE_CONFIG_DIR: path.join(root, "config"),
    SUPERCODE_DB: path.join(root, "supercode.db"),
    SUPERCODE_DISABLE_FILEWATCHER: "true",
    SUPERCODE_TEST_HOME: root,
    XDG_CACHE_HOME: path.join(root, "cache"),
    XDG_CONFIG_HOME: path.join(root, "xdg-config"),
    XDG_DATA_HOME: path.join(root, "data"),
    XDG_STATE_HOME: path.join(root, "state"),
    ...overrides,
  }
}
