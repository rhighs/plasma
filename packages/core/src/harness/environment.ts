export * as HarnessEnvironment from "./environment.js"

// These are the process-discovery, home, temporary-directory, and locale values a local provider
// may need. Deliberately do not inherit arbitrary host variables such as provider tokens or
// runtime flags; server-owned launch construction supplies any additional provider setting.
const childEnvironmentKeys = [
  "APPDATA",
  "COMSPEC",
  "HOME",
  "HOMEDRIVE",
  "HOMEPATH",
  "LANG",
  "LC_ALL",
  "LC_CTYPE",
  "LOCALAPPDATA",
  "PATH",
  "PATHEXT",
  "TEMP",
  "TMP",
  "TMPDIR",
  "USER",
  "USERNAME",
  "USERPROFILE",
  "WINDIR",
  "XDG_CACHE_HOME",
  "XDG_CONFIG_HOME",
  "XDG_DATA_HOME",
  "XDG_RUNTIME_DIR",
  "SYSTEMROOT",
] as const

export function child(overrides: Readonly<Record<string, string>> | undefined = undefined) {
  return {
    ...Object.fromEntries(
      childEnvironmentKeys.flatMap((key) => {
        const value = process.env[key]
        return value === undefined ? [] : [[key, value]]
      }),
    ),
    ...overrides,
  }
}
