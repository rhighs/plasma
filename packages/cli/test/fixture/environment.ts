import path from "node:path"

export function isolatedEnv(root: string, overrides: Record<string, string | undefined> = {}) {
  return {
    ...process.env,
    HOME: root,
    PLASMA_CLI_CONFIG_CONTENT: undefined,
    PLASMA_CONFIG_CONTENT: "{}",
    PLASMA_CONFIG_DIR: path.join(root, "config"),
    PLASMA_DB: path.join(root, "plasma.db"),
    PLASMA_DISABLE_FILEWATCHER: "true",
    PLASMA_TEST_HOME: root,
    XDG_CACHE_HOME: path.join(root, "cache"),
    XDG_CONFIG_HOME: path.join(root, "xdg-config"),
    XDG_DATA_HOME: path.join(root, "data"),
    XDG_STATE_HOME: path.join(root, "state"),
    ...overrides,
  }
}
