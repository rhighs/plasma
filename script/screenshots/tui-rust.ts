// Regenerates docs/screenshots from the Rust binary. It uses the same PTY
// harness as script/smoke/tui-rust.ts: a real terminal, a mock provider and an
// isolated XDG tree. Required:
//   SMOKE_ROOT   the isolated tree (created by script/screenshots/take.sh)
//   REPO         this checkout
// and Google Chrome for the PNG render.
import path from "node:path"
import { startPty, type Pty } from "../tui-pty"

const repo = process.env.REPO ?? path.resolve(import.meta.dirname, "../..")
const root = process.env.SMOKE_ROOT
if (!root) throw new Error("SMOKE_ROOT is required")
const chrome = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
const out = path.join(repo, "docs/screenshots")
const cli = path.join(repo, "packages/cli/src/index.ts")
const binary = process.env.PLASMA_TUI_BIN ?? path.join(repo, "target/debug/plasma-tui")

type Launch = {
  readonly name: string
  readonly cols?: number
  readonly rows?: number
  readonly glyphs?: "ascii"
  readonly color?: "mono"
}

const launch = async (options: Launch) => {
  const data = path.join(root, `data-${options.name}`)
  const state = path.join(root, `state-${options.name}`)
  await Bun.$`mkdir -p ${data} ${state}`.quiet()
  const command = [
    "bash",
    "-c",
    `printf '$ plasma\\n'; exec '${process.execPath}' run '${cli}' '${path.join(root, "project")}' --standalone`,
  ]
  const pty = startPty({
    command,
    cwd: path.join(root, "project"),
    cols: options.cols ?? 120,
    rows: options.rows ?? 30,
    environment: {
      ...process.env,
      XDG_CONFIG_HOME: path.join(root, "config"),
      XDG_DATA_HOME: data,
      XDG_STATE_HOME: state,
      XDG_CACHE_HOME: path.join(root, "cache"),
      PLASMA_CONFIG: path.join(root, "plasma.json"),
      PLASMA_TUI_BIN: binary,
      PLASMA_GLYPHS: options.glyphs ?? "blocks",
      PLASMA_COLOR: options.color ?? "truecolor",
      TERM: "xterm-256color",
      COLORTERM: "truecolor",
    },
  })
  await pty.waitFor(options.glyphs === "ascii" ? "> " : "›", 45_000)
  await pty.wait(400)
  return pty
}

const prompt = async (pty: Pty, text: string) => {
  pty.write(text)
  await pty.wait(250)
  pty.write("\r")
}

const capture = async (pty: Pty, name: string, cols = 120, rows = 30) => {
  const ans = path.join(root, `${name}.ans`)
  const html = path.join(root, `${name}.html`)
  await Bun.write(ans, pty.output())
  await Bun.$`bun ${path.join(import.meta.dirname, "ansi2xterm.ts")} ${ans} ${html} ${name} ${String(cols)} ${String(rows)}`.quiet()
  const width = Math.ceil(cols * 8.4) + 40
  const height = Math.ceil(rows * 15.5) + 36
  await Bun.$`"${chrome}" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=2 --window-size=${String(width)},${String(height)} --virtual-time-budget=8000 --screenshot=${path.join(out, `${name}.png`)} file://${html}`.quiet()
  console.log(`shot ${name}`)
}

// Esc returns from any child session; ctrl+c on the empty prompt then quits.
const close = async (pty: Pty) => {
  pty.write("\u001b")
  await pty.wait(800)
  pty.write("\u0003")
  await pty.close().catch(() => 0)
}

// Home is a fresh data tree: no session, just the prompt and status line.
{
  const pty = await launch({ name: "home" })
  await capture(pty, "home", 120, 30)
  await close(pty)
}

{
  const pty = await launch({ name: "session" })
  await prompt(pty, "hello")
  await pty.waitFor("smoke-ok: hello", 45_000)
  await prompt(pty, "please use a tool")
  await pty.waitFor("smoke-tool-ok", 45_000)
  await pty.wait(800)
  await capture(pty, "session", 120, 30)

  await prompt(pty, "guard this")
  await pty.waitFor("allow once", 30_000)
  await capture(pty, "permission", 120, 30)
  pty.write("a")
  await pty.waitFor("tool said", 30_000)
  await pty.wait(300)
  await close(pty)
}

{
  const pty = await launch({ name: "ascii", glyphs: "ascii" })
  await prompt(pty, "hello")
  await pty.waitFor("smoke-ok: hello", 45_000)
  await pty.wait(800)
  await capture(pty, "ascii", 120, 30)
  await close(pty)
}

// The session switcher over a session with a finished turn.
{
  const pty = await launch({ name: "sessions" })
  await prompt(pty, "hello")
  await pty.waitFor("smoke-ok: hello", 45_000)
  await pty.wait(800)
  pty.write("\u0013")
  await pty.waitScreen(/┌ sessions ─/, 15_000)
  await pty.wait(600)
  await capture(pty, "sessions", 120, 30)
  pty.write("\u001b")
  await close(pty)
}

// A finished workflow run: the list, then its progress view.
const workflow = async (name: string, cols: number, rows: number) => {
  const pty = await launch({ name, cols, rows })
  await prompt(pty, "hello")
  await pty.waitFor("smoke-ok: hello", 45_000)
  pty.write("\u0017")
  await pty.waitScreen(/smoke · ready · launch/, 15_000)
  await pty.wait(300)
  pty.write("\r")
  await pty.waitScreen("o once", 15_000)
  pty.write("o")
  await pty.waitScreen(/smoke · done/, 60_000)
  pty.write("\r")
  await pty.waitScreen(/Greet[\s\S]*Check/, 15_000)
  await pty.wait(600)
  await capture(pty, name, cols, rows)
  pty.write("\u001b")
  await pty.wait(300)
  pty.write("\u001b")
  await close(pty)
}
await workflow("workflow", 120, 30)
await workflow("workflow-60", 60, 32)

{
  const pty = await launch({ name: "narrow", cols: 60, rows: 32 })
  await prompt(pty, "hello")
  await pty.waitFor("smoke-ok: hello", 45_000)
  await pty.wait(800)
  await capture(pty, "narrow-60", 60, 32)
  await close(pty)
}
