import { expect, test } from "bun:test"
import { chmod, mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import {
  TUI_BIN,
  TUI_CLIENT_VERSION,
  TUI_DEV,
  TUI_RELOAD_EXIT_CODE,
  TUI_RELOAD_STATE,
  TuiBinaryMissingError,
  TuiVersionMismatchError,
  resolveTuiBinary,
  runTuiProcess,
} from "../src/tui-process"
import type { TuiReloadState } from "../src/reload-state"

test("an explicit override wins over the release layout", async () => {
  await using directory = await fixture()
  const override = await executable(directory.path, "custom-tui", "#!/bin/sh\nexit 0\n")
  await executable(directory.path, "packages/cli/dist/plasma-tui", "#!/bin/sh\nexit 0\n")
  expect(
    resolveTuiBinary({
      cwd: directory.path,
      packageRoot: path.join(directory.path, "packages/cli"),
      executable: path.join(directory.path, "bin/bun"),
      environment: { [TUI_BIN]: override },
    }),
  ).toBe(override)
})

test("the release layout is resolved without consulting the current directory", async () => {
  await using directory = await fixture()
  const release = await executable(directory.path, "packages/cli/dist/plasma-tui", "#!/bin/sh\nexit 0\n")
  expect(
    resolveTuiBinary({
      cwd: path.join(directory.path, "project"),
      packageRoot: path.join(directory.path, "packages/cli"),
      executable: path.join(directory.path, "bin/bun"),
      environment: {},
    }),
  ).toBe(release)
})

test("windows resolves the .exe sidecar next to the installed binary without execute bits", async () => {
  await using directory = await fixture()
  const sidecar = path.join(directory.path, "dist/plasma-tui.exe")
  await Bun.write(sidecar, "MZ")
  await Bun.write(path.join(directory.path, "dist/plasma-tui"), "not the windows client")
  await chmod(sidecar, 0o644)
  expect(
    resolveTuiBinary({
      cwd: directory.path,
      packageRoot: path.join(directory.path, "packages/cli"),
      executable: path.join(directory.path, "dist/plasma.exe"),
      environment: {},
      platform: "win32",
    }),
  ).toBe(sidecar)
  expect(() =>
    resolveTuiBinary({
      cwd: directory.path,
      packageRoot: path.join(directory.path, "packages/cli"),
      executable: path.join(directory.path, "dist/plasma"),
      environment: {},
      platform: "linux",
    }),
  ).toThrow(TuiBinaryMissingError)
})

test("a workspace build needs the explicit development opt-in", async () => {
  await using directory = await fixture()
  const build = await executable(directory.path, "repo/target/debug/plasma-tui", "#!/bin/sh\nexit 0\n")
  const options = {
    cwd: path.join(directory.path, "repo"),
    packageRoot: path.join(directory.path, "repo/packages/cli"),
    executable: path.join(directory.path, "repo/bin/bun"),
  }
  expect(() => resolveTuiBinary({ ...options, environment: {} })).toThrow(TuiBinaryMissingError)
  expect(resolveTuiBinary({ ...options, environment: { [TUI_DEV]: "1" } })).toBe(build)
})

test("a workspace build is found under CARGO_TARGET_DIR", async () => {
  await using directory = await fixture()
  const build = await executable(directory.path, "cargo-out/release/plasma-tui", "#!/bin/sh\nexit 0\n")
  await executable(directory.path, "repo/target/debug/plasma-tui", "#!/bin/sh\nexit 0\n")
  expect(
    resolveTuiBinary({
      cwd: path.join(directory.path, "repo"),
      packageRoot: path.join(directory.path, "repo/packages/cli"),
      executable: path.join(directory.path, "repo/bin/bun"),
      environment: { [TUI_DEV]: "1", CARGO_TARGET_DIR: path.join(directory.path, "cargo-out") },
    }),
  ).toBe(build)
})

test("a binary in the current directory's target is never executed", async () => {
  await using directory = await fixture()
  await executable(directory.path, "project/target/debug/plasma-tui", "#!/bin/sh\nexit 0\n")
  expect(() =>
    resolveTuiBinary({
      cwd: path.join(directory.path, "project"),
      packageRoot: path.join(directory.path, "repo/packages/cli"),
      executable: path.join(directory.path, "repo/bin/bun"),
      environment: { [TUI_DEV]: "1" },
    }),
  ).toThrow(TuiBinaryMissingError)
})

test("the missing binary message names one build and install instruction", async () => {
  await using directory = await fixture()
  const message = captureThrow(() =>
    resolveTuiBinary({
      cwd: directory.path,
      packageRoot: path.join(directory.path, "packages/cli"),
      executable: path.join(directory.path, "bin/bun"),
      environment: {},
    }),
  )
  expect(message).toContain("plasma-tui is not installed.")
  expect(message).toContain("cargo build --release -p plasma-tui")
  expect(message).toContain(TUI_BIN)
})

test("the handshake reaches the child on stdin, not argv or the environment", async () => {
  await using directory = await fixture()
  const stdin = path.join(directory.path, "stdin")
  const argv = path.join(directory.path, "argv")
  const environment = path.join(directory.path, "environment")
  const binary = await executable(
    directory.path,
    "tui",
    `#!/bin/sh
if [ "$1" = "--version" ]; then echo "plasma-tui ${TUI_CLIENT_VERSION}"; exit 0; fi
cat > "$CAPTURE_STDIN"
printf '%s\\n' "$@" > "$CAPTURE_ARGV"
env > "$CAPTURE_ENV"
exit 0
`,
  )
  const stateFile = path.join(directory.path, "reload")
  const result = await runTuiProcess({
    handshake: {
      version: 1,
      clientVersion: TUI_CLIENT_VERSION,
      endpoint: { url: "http://127.0.0.1:4096", auth: { username: "plasma", password: "secret-value" } },
      registrationFile: path.join(directory.path, "service.json"),
      args: { continue: true, screen: "inline" },
    },
    reloadStateFile: stateFile,
    environment: {
      ...process.env,
      PLASMA_PASSWORD: "secret-value",
      CAPTURE_STDIN: stdin,
      CAPTURE_ARGV: argv,
      CAPTURE_ENV: environment,
    },
    binary: { environment: { ...process.env, [TUI_BIN]: binary } },
  })
  expect(result.exitCode).toBe(0)
  expect(JSON.parse(await Bun.file(stdin).text())).toEqual({
    version: 1,
    clientVersion: TUI_CLIENT_VERSION,
    endpoint: { url: "http://127.0.0.1:4096", auth: { username: "plasma", password: "secret-value" } },
    registrationFile: path.join(directory.path, "service.json"),
    args: { continue: true, screen: "inline" },
  })
  expect(await Bun.file(argv).text()).not.toContain("secret-value")
  const childEnvironment = await Bun.file(environment).text()
  expect(childEnvironment).not.toContain("secret-value")
  expect(childEnvironment).not.toContain(`${TUI_BIN}=`)
  expect(childEnvironment).toContain(`${TUI_RELOAD_STATE}=${stateFile}`)
})

test("exit code 75 returns the reload state and removes the state file", async () => {
  await using directory = await fixture()
  const binary = await executable(
    directory.path,
    "tui",
    `#!/bin/sh
if [ "$1" = "--version" ]; then echo "plasma-tui ${TUI_CLIENT_VERSION}"; exit 0; fi
cat > /dev/null
printf '%s' "$RELOAD_PAYLOAD" > "$PLASMA_TUI_RELOAD_STATE"
exit 75
`,
  )
  const stateFile = path.join(directory.path, "reload")
  const state = {
    intent: { type: "session", sessionID: "ses_reload" },
    startup: { routeConsumed: true, promptConsumed: false, promptID: "msg_reload" },
  } satisfies TuiReloadState
  const result = await runTuiProcess({
    handshake: {
      version: 1,
      clientVersion: TUI_CLIENT_VERSION,
      endpoint: { url: "http://127.0.0.1:4096" },
      args: { continue: false },
    },
    reloadStateFile: stateFile,
    environment: { ...process.env, RELOAD_PAYLOAD: JSON.stringify(state) },
    binary: { environment: { ...process.env, [TUI_BIN]: binary } },
  })
  expect(result.exitCode).toBe(TUI_RELOAD_EXIT_CODE)
  expect(result.reloadState).toEqual(state)
  expect(await Bun.file(stateFile).exists()).toBe(false)
})

test("aborting on a replacement stops the client without reload state", async () => {
  await using directory = await fixture()
  const binary = await executable(
    directory.path,
    "tui",
    `#!/bin/sh
if [ "$1" = "--version" ]; then echo "plasma-tui ${TUI_CLIENT_VERSION}"; exit 0; fi
cat > /dev/null
exec sleep 30
`,
  )
  const controller = new AbortController()
  const started = Date.now()
  const running = runTuiProcess({
    handshake: {
      version: 1,
      clientVersion: TUI_CLIENT_VERSION,
      endpoint: { url: "http://127.0.0.1:4096" },
      args: { continue: false },
    },
    reloadStateFile: path.join(directory.path, "reload"),
    binary: { environment: { ...process.env, [TUI_BIN]: binary } },
    signal: controller.signal,
  })
  controller.abort()
  const result = await running
  expect(result.exitCode).not.toBe(TUI_RELOAD_EXIT_CODE)
  expect(result.reloadState).toBeUndefined()
  expect(Date.now() - started).toBeLessThan(10_000)
})

test("a client stopped for a replacement hands off the session it recorded", async () => {
  await using directory = await fixture()
  const binary = await executable(
    directory.path,
    "tui",
    `#!/bin/sh
if [ "$1" = "--version" ]; then echo "plasma-tui ${TUI_CLIENT_VERSION}"; exit 0; fi
cat > /dev/null
printf '%s' "$RELOAD_PAYLOAD" > "$PLASMA_TUI_RELOAD_STATE"
touch "$RECORDED"
exec sleep 30
`,
  )
  const stateFile = path.join(directory.path, "reload")
  const recorded = path.join(directory.path, "recorded")
  const state = {
    intent: { type: "session", sessionID: "ses_active" },
    startup: { routeConsumed: true, promptConsumed: true },
  } satisfies TuiReloadState
  const controller = new AbortController()
  const running = runTuiProcess({
    handshake: {
      version: 1,
      clientVersion: TUI_CLIENT_VERSION,
      endpoint: { url: "http://127.0.0.1:4096" },
      args: { continue: false },
    },
    reloadStateFile: stateFile,
    environment: { ...process.env, RELOAD_PAYLOAD: JSON.stringify(state), RECORDED: recorded },
    binary: { environment: { ...process.env, [TUI_BIN]: binary } },
    signal: controller.signal,
  })
  while (!(await Bun.file(recorded).exists())) await Bun.sleep(10)
  controller.abort()
  const result = await running
  expect(result.exitCode).not.toBe(TUI_RELOAD_EXIT_CODE)
  expect(result.reloadState).toEqual(state)
  expect(await Bun.file(stateFile).exists()).toBe(false)
})

test("a version mismatch prints both versions and never runs the client", async () => {
  await using directory = await fixture()
  const ran = path.join(directory.path, "ran")
  const probeEnvironment = path.join(directory.path, "probe-env")
  const binary = await executable(
    directory.path,
    "tui",
    `#!/bin/sh
if [ "$1" = "--version" ]; then env > "${probeEnvironment}"; echo "plasma-tui 9.9.9"; exit 0; fi
touch "${ran}"
exit 0
`,
  )
  const error = await captureRejection(() =>
    runTuiProcess({
      handshake: {
        version: 1,
        clientVersion: TUI_CLIENT_VERSION,
        endpoint: { url: "http://127.0.0.1:4096" },
        args: { continue: false },
      },
      environment: { ...process.env, PLASMA_PASSWORD: "secret-value" },
      binary: { environment: { ...process.env, [TUI_BIN]: binary } },
    }),
  )
  expect(error).toBeInstanceOf(TuiVersionMismatchError)
  expect(error.message).toContain(TUI_CLIENT_VERSION)
  expect(error.message).toContain("9.9.9")
  expect(await Bun.file(ran).exists()).toBe(false)
  const probe = await Bun.file(probeEnvironment).text()
  expect(probe).not.toContain("secret-value")
  expect(probe).not.toContain(`${TUI_BIN}=`)
})

test("a binary that cannot answer --version is never handed the handshake", async () => {
  await using directory = await fixture()
  const stdin = path.join(directory.path, "stdin")
  const binary = await executable(
    directory.path,
    "tui",
    `#!/bin/sh
if [ "$1" = "--version" ]; then exit 3; fi
cat > "${stdin}"
exit 0
`,
  )
  const error = await captureRejection(() =>
    runTuiProcess({
      handshake: {
        version: 1,
        clientVersion: TUI_CLIENT_VERSION,
        endpoint: { url: "http://127.0.0.1:4096" },
        args: { continue: false },
      },
      binary: { environment: { ...process.env, [TUI_BIN]: binary } },
    }),
  )
  expect(error).toBeInstanceOf(TuiBinaryMissingError)
  expect(error.message).toContain("--version")
  expect(await Bun.file(stdin).exists()).toBe(false)
})

async function fixture() {
  const directory = await mkdtemp(path.join(os.tmpdir(), "plasma-tui-process-"))
  return {
    path: directory,
    async [Symbol.asyncDispose]() {
      await rm(directory, { recursive: true, force: true })
    },
  }
}

async function executable(root: string, relative: string, source: string) {
  const file = path.join(root, relative)
  await Bun.write(file, source)
  await chmod(file, 0o755)
  return file
}

async function captureRejection(run: () => Promise<unknown>) {
  try {
    await run()
  } catch (error) {
    return error instanceof Error ? error : new Error(String(error))
  }
  throw new Error("expected the call to reject")
}

function captureThrow(run: () => unknown) {
  try {
    run()
  } catch (error) {
    return error instanceof Error ? error.message : String(error)
  }
  throw new Error("expected the call to throw")
}

test("the interactive command refuses the auto-accept flags before it starts anything", async () => {
  for (const flag of ["--auto", "--yolo", "--dangerously-skip-permissions"]) {
    const child = Bun.spawn([process.execPath, "run", path.join(import.meta.dir, "../src/index.ts"), flag], {
      env: { ...process.env, [TUI_BIN]: "/nonexistent/plasma-tui" },
      stdout: "pipe",
      stderr: "pipe",
    })
    const [stderr, exitCode] = await Promise.all([new Response(child.stderr).text(), child.exited])
    expect(exitCode).toBe(2)
    expect(stderr).toContain("do not apply to the interactive TUI")
    expect(stderr).toContain("plasma run")
  }
})

test("the interactive command refuses --inline together with --fullscreen", async () => {
  const child = Bun.spawn(
    [process.execPath, "run", path.join(import.meta.dir, "../src/index.ts"), "--inline", "--fullscreen"],
    {
      env: { ...process.env, [TUI_BIN]: "/nonexistent/plasma-tui" },
      stdout: "pipe",
      stderr: "pipe",
    },
  )
  const [stderr, exitCode] = await Promise.all([new Response(child.stderr).text(), child.exited])
  expect(exitCode).toBe(2)
  expect(stderr).toContain("--inline and --fullscreen")
})
