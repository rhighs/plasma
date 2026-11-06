// A real pty for the Rust client. The smoke and the screenshot run share this
// harness: both launch the same CLI, drive the same keys and read the same raw
// terminal bytes.
//
// With `tmux: true` the command runs in a pane of a private tmux server
// instead of the Python bridge. tmux is then the terminal the client sees (it
// answers cursor queries itself and sets TERM and TMUX), keys go in through
// `send-keys -H`, and `pipe-pane` records the bytes the client writes, so every
// check reads the same raw stream in both modes.
import { mkdtempSync, readFileSync, rmSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { createScreen } from "./tui-screen"

export type PtyOptions = {
  readonly command: readonly string[]
  readonly cwd: string
  readonly environment: Readonly<Record<string, string | undefined>>
  readonly cols?: number
  readonly rows?: number
  readonly tmux?: boolean
}

export type Pty = {
  /** Every raw byte the terminal has produced so far. */
  readonly output: () => string
  /** The visible terminal rows as the emulated screen shows them now. */
  readonly screen: () => string
  /** Resolve once the visible screen matches `needle`. */
  readonly waitScreen: (needle: string | RegExp, timeoutMs?: number) => Promise<void>
  readonly write: (text: string) => void
  /** Resolve once the output contains `needle`, or reject at the deadline. */
  readonly waitFor: (needle: string | RegExp, timeoutMs?: number) => Promise<void>
  /** Resolve once the output stops matching; useful for a dismissed overlay. */
  readonly waitGone: (needle: string | RegExp, timeoutMs?: number) => Promise<void>
  /** Resolve once the most recent terminal output no longer contains `needle`. */
  readonly waitTailGone: (needle: string, timeoutMs?: number) => Promise<void>
  readonly wait: (ms: number) => Promise<void>
  /** The child's exit code; both transports forward the child's status. */
  readonly exited: () => Promise<number>
  readonly close: () => Promise<number>
}

const bridge = path.join(import.meta.dirname, "pty-bridge.py")

type Transport = {
  readonly text: () => string
  readonly closed: () => boolean
  readonly write: (value: string) => void
  readonly exit: Promise<number>
  readonly end: () => void
  readonly kill: () => void
}

export function startPty(options: PtyOptions): Pty {
  const transport = options.tmux ? tmuxTransport(options) : bridgeTransport(options)
  const output = transport.text
  const emulated = createScreen(options.cols ?? 120, options.rows ?? 40)
  let fed = 0
  const screen = () => {
    const text = output()
    emulated.feed(text.slice(fed))
    fed = text.length
    return emulated.rows().join("\n")
  }
  const waitScreen = async (needle: string | RegExp, timeoutMs = 30_000) => {
    const start = Date.now()
    const found = () => (typeof needle === "string" ? screen().includes(needle) : needle.test(screen()))
    while (Date.now() - start < timeoutMs) {
      if (found()) return
      if (transport.closed()) break
      await Bun.sleep(50)
    }
    throw new Error(`timed out waiting for ${needle.toString()} on screen\n--- screen ---\n${screen()}`)
  }
  const matches = (needle: string | RegExp) =>
    typeof needle === "string" ? output().includes(needle) : needle.test(output())
  const waitFor = async (needle: string | RegExp, timeoutMs = 30_000) => {
    const start = Date.now()
    while (Date.now() - start < timeoutMs) {
      if (matches(needle)) return
      if (transport.closed()) break
      await Bun.sleep(50)
    }
    throw new Error(`timed out waiting for ${needle.toString()}\n--- terminal tail ---\n${output().slice(-4000)}`)
  }
  const waitGone = async (needle: string | RegExp, timeoutMs = 15_000) => {
    const start = Date.now()
    while (Date.now() - start < timeoutMs) {
      if (!matches(needle)) return
      if (transport.closed()) return
      await Bun.sleep(50)
    }
    throw new Error(`still showing ${needle.toString()}\n${output().slice(-2000)}`)
  }
  const waitTailGone = async (needle: string, timeoutMs = 15_000) => {
    const start = Date.now()
    while (Date.now() - start < timeoutMs) {
      if (!output().slice(-2_000).includes(needle)) return
      if (transport.closed()) return
      await Bun.sleep(100)
    }
    throw new Error(`the tail still shows ${needle}\n${output().slice(-1000)}`)
  }
  return {
    output,
    screen,
    waitScreen,
    write: transport.write,
    waitFor,
    waitGone,
    waitTailGone,
    wait: (ms) => Bun.sleep(ms),
    exited: () => transport.exit,
    close: async (timeoutMs = 15_000) => {
      transport.end()
      const timeout = Bun.sleep(timeoutMs).then(() => "timeout" as const)
      const result = await Promise.race([transport.exit, timeout])
      if (result === "timeout") {
        transport.kill()
        throw new Error(`the client did not exit within ${timeoutMs}ms\n${output().slice(-2000)}`)
      }
      return result
    },
  }
}

function bridgeTransport(options: PtyOptions): Transport {
  const child = Bun.spawn(
    ["python3", bridge, String(options.cols ?? 120), String(options.rows ?? 40), ...options.command],
    {
      cwd: options.cwd,
      env: options.environment,
      stdin: "pipe",
      stdout: "pipe",
      stderr: "ignore",
    },
  )
  const decoder = new TextDecoder()
  let text = ""
  let closed = false
  const reading = (async () => {
    const reader = child.stdout.getReader()
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      text += decoder.decode(value, { stream: true })
    }
    closed = true
  })()
  return {
    text: () => text,
    closed: () => closed,
    write: (value) => {
      void child.stdin.write(value)
      void child.stdin.flush()
    },
    exit: reading.then(() => child.exited),
    end: () => void child.stdin.end(),
    kill: () => child.kill(),
  }
}

function tmuxTransport(options: PtyOptions): Transport {
  const dir = mkdtempSync(path.join(os.tmpdir(), "plasma-tmux-"))
  const socket = path.join(dir, "socket")
  const log = path.join(dir, "pane.log")
  const gate = path.join(dir, "go")
  const tmux = (...args: string[]) =>
    Bun.spawnSync(["tmux", "-S", socket, "-f", "/dev/null", ...args], {
      env: options.environment,
      stdout: "pipe",
      stderr: "pipe",
    })
  const quote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`
  // The pane waits for the gate so `pipe-pane` is attached before the client
  // writes its first byte; the startup sequences are checked in this mode too.
  const script = `cd ${quote(options.cwd)} && while [ ! -e ${quote(gate)} ]; do sleep 0.02; done; exec ${options.command.map(quote).join(" ")}`
  const cols = String(options.cols ?? 120)
  const rows = String(options.rows ?? 40)
  const started = tmux("new-session", "-d", "-s", "smoke", "-x", cols, "-y", rows, "sh", "-c", script)
  if (started.exitCode !== 0) throw new Error(`tmux new-session failed: ${started.stderr.toString()}`)
  tmux("set-option", "-t", "smoke", "remain-on-exit", "on")
  tmux("pipe-pane", "-o", "-t", "smoke", `cat >> ${quote(log)}`)
  Bun.spawnSync(["touch", gate])
  let closed = false
  let cache = ""
  const read = () => {
    if (closed) return cache
    try {
      cache = readFileSync(log, "utf8")
    } catch {}
    return cache
  }
  const status = () =>
    tmux("display-message", "-p", "-t", "smoke", "#{pane_dead} #{pane_dead_status}").stdout.toString().trim()
  const exit = (async () => {
    while (true) {
      const [dead, code] = status().split(" ")
      if (dead === "1" || !dead) {
        // pipe-pane flushes asynchronously after the pane's last write.
        await Bun.sleep(300)
        read()
        closed = true
        tmux("kill-server")
        rmSync(dir, { recursive: true, force: true })
        return dead === "1" ? Number(code ?? 1) : 1
      }
      await Bun.sleep(100)
    }
  })()
  return {
    text: read,
    closed: () => closed,
    write: (value) => {
      const bytes = Array.from(new TextEncoder().encode(value), (byte) => byte.toString(16).padStart(2, "0"))
      tmux("send-keys", "-t", "smoke", "-H", ...bytes)
    },
    exit,
    end: () => {},
    kill: () => void tmux("kill-server"),
  }
}

/** Terminal restore is what a user sees after the client exits. */
export const RESTORE_SEQUENCES = ["\x1b[?2004l", "\x1b[?1004l", "\x1b[?25h"]

/** The bracketed-paste and focus modes the client turns on. */
export const STARTUP_SEQUENCES = ["\x1b[?2004h", "\x1b[?1004h"]
