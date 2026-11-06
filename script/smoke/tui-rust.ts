// The release gate the plan asks for. A real PTY (or a tmux pane with
// SMOKE_TMUX=1) launches the Rust client through the CLI against the mock
// provider and checks, in three launches:
//
//   1. stream, approve, interrupt, a workflow run with its consent gate and
//      progress view, quit and terminal restore;
//   2. a relaunch on the same data: a fresh home, a second session, and the
//      session switcher back to the first;
//   3. reconnect: the client follows a server that stops and comes back;
//   4. a stop signal erases the inline viewport before the parent writes.
//
// Across all of them no credential may appear in any process argv, in the logs
// or in any file the run leaves behind. Run through
// `script/smoke/tui-rust-smoke.sh`, which owns the mock provider and the
// isolated XDG tree.
//
// AE coverage (docs/brainstorms/2026-10-23-rust-tui-requirements.md):
//   automated here: AE4 (enter opens the subagent's child session, escape
//   returns to the parent page), AE5 (inline permission request), AE6 (mid-run
//   the live line and the progress header agree on phase, agents and percent;
//   drill into the phase, then the agent's prompt), AE10 (reconnect and
//   refetch after a dropped stream).
//   automated in cargo tests: AE1, AE2, AE3, AE7, AE8, AE9 (buffer snapshots in
//   crates/plasma-tui/tests and reducer tests in crates/plasma-tui-core).
//   manual: AE9 on a terminal that really renders emoji at unstable widths.
//   AE4's "same scroll position" is a recorded deviation (plan, Recorded
//   Deviations): the parent's page is re-emitted at its newest rows.
import { existsSync, readFileSync } from "node:fs"
import { readdir, readFile } from "node:fs/promises"
import path from "node:path"
import { RESTORE_SEQUENCES, STARTUP_SEQUENCES, startPty, type Pty } from "../tui-pty"

const repo = process.env.REPO ?? path.resolve(import.meta.dirname, "../..")
const root = process.env.SMOKE_ROOT
if (!root) throw new Error("SMOKE_ROOT is required")

const tmux = process.env.SMOKE_TMUX === "1"
const cols = Number(process.env.SMOKE_COLS ?? 120)
const rows = Number(process.env.SMOKE_ROWS ?? 40)
const serverPort = Number(process.env.SMOKE_SERVER_PORT ?? 48994)
// Generated per run so the only copies are the ones the run itself writes.
const secret = `smoke-${crypto.randomUUID()}`
const data = path.join(root, "data")
const config = path.join(root, "config")
const state = path.join(root, "state")
const cache = path.join(root, "cache")
const tmp = path.join(root, "tmp")
const project = path.join(root, "project")
const cli = path.join(repo, "packages/cli/src/index.ts")
const binary = process.env.PLASMA_TUI_BIN ?? path.join(repo, "target/debug/plasma-tui")
/** Plan U9: cold start to interactive once the server is ready. */
const COLD_START_BUDGET_MS = Number(process.env.SMOKE_COLD_START_BUDGET_MS ?? 300)

const environment = {
  ...process.env,
  XDG_CONFIG_HOME: config,
  XDG_DATA_HOME: data,
  XDG_STATE_HOME: state,
  XDG_CACHE_HOME: cache,
  TMPDIR: tmp,
  PLASMA_CONFIG: path.join(root, "plasma.json"),
  PLASMA_TUI_BIN: binary,
  PLASMA_PASSWORD: secret,
  TERM: "xterm-256color",
  COLORTERM: "truecolor",
}

let failures = 0
/** The launch a failed step dumps to SMOKE_ROOT/fail-N.ans. */
let current: Pty | undefined
const check = (name: string, condition: boolean, detail = "") => {
  if (condition) {
    console.log(`ok   ${name}`)
    return
  }
  failures += 1
  console.log(`FAIL ${name}${detail ? `: ${detail}` : ""}`)
}
const step = async (name: string, run: () => Promise<void>) => {
  const started = Date.now()
  try {
    await run()
    console.log(`ok   ${name} (${Date.now() - started}ms)`)
  } catch (error) {
    failures += 1
    console.log(`FAIL ${name}: ${error instanceof Error ? error.message : String(error)}`)
    if (current) await Bun.write(path.join(root, `fail-${failures}.ans`), current.output())
  }
}

const launch = (args: readonly string[]) => {
  current = startPty({
    command: [process.execPath, "run", cli, project, ...args],
    cwd: project,
    cols,
    rows,
    tmux,
    environment,
  })
  return current
}

/** Wait for `needle` in output written after `mark` (an earlier output length). */
const waitAfter = async (pty: Pty, mark: number, needle: RegExp, timeoutMs: number) => {
  const start = Date.now()
  while (Date.now() - start < timeoutMs) {
    if (needle.test(pty.output().slice(mark))) return
    await pty.wait(50)
  }
  throw new Error(`timed out waiting for ${needle} after the mark\n${pty.output().slice(-2000)}`)
}

/** Match rendered words in raw output: the frame diff moves the cursor over a
 * space whose cell did not change instead of writing it. */
const words = (text: string) =>
  new RegExp(
    text
      .split(" ")
      .map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
      .join("(?: |\\x1b\\[\\d+;\\d+H)+"),
  )

const prompt = async (pty: Pty, text: string) => {
  pty.write(text)
  await pty.wait(250)
  pty.write("\r")
}

const readLog = (name: string) => readFile(path.join(data, "plasma/log", name), "utf8").catch(() => "")

/** Wait until every started execution has settled. The client logs these event
 * names (never their bodies) to tui.log for exactly this check. */
const waitForSettled = async (pty: Pty) => {
  const start = Date.now()
  while (Date.now() - start < 20_000) {
    const log = await readLog("tui.log")
    const started = (log.match(/event session\.execution\.started/g) ?? []).length
    const settled = (log.match(/event session\.execution\.(succeeded|failed|interrupted)/g) ?? []).length
    if (started > 0 && settled >= started) return
    await pty.wait(100)
  }
  throw new Error("the interrupted turn never settled")
}

/** No running process may carry the password on its command line. */
const checkArgv = (when: string) => {
  const ps = Bun.spawnSync(["ps", "-A", "-ww", "-o", "pid=,args="], { stdout: "pipe" }).stdout.toString()
  const leaks = ps.split("\n").filter((line) => line.includes(secret))
  const clients = ps.split("\n").filter((line) => line.includes("plasma-tui")).length
  check(`no argv carries the password (${when}, ${clients} client processes)`, leaks.length === 0, leaks.join("; "))
}

const quit = async (pty: Pty) => {
  await pty.wait(1_000)
  pty.write("\u0003")
  return pty.close()
}

const latestColdStart = async () => {
  const matches = [...(await readLog("tui.log")).matchAll(/interactive (\d+)ms after handshake/g)]
  return matches.length === 0 ? undefined : Number(matches[matches.length - 1]?.[1])
}

console.log(`terminal: ${tmux ? "tmux pane" : "pty bridge"} ${cols}x${rows}`)

// 1. The daily loop and a workflow run.
{
  const pty = launch(["--standalone"])
  const launched = Date.now()
  await step("launch renders the prompt", async () => {
    await pty.waitFor("›", 45_000)
  })
  console.log(`     launch to first prompt: ${Date.now() - launched}ms (CLI, server and client)`)

  await step("cold start to interactive after the server is ready", async () => {
    const start = Date.now()
    let ms = await latestColdStart()
    while (ms === undefined && Date.now() - start < 5_000) {
      await pty.wait(50)
      ms = await latestColdStart()
    }
    if (ms === undefined) throw new Error("tui.log has no cold-start line")
    console.log(`     handshake to first frame: ${ms}ms (budget ${COLD_START_BUDGET_MS}ms)`)
    check("cold start is inside the budget", ms <= COLD_START_BUDGET_MS, `${ms}ms`)
  })

  await step("startup enables bracketed paste and focus", async () => {
    const output = pty.output()
    for (const sequence of STARTUP_SEQUENCES) check(`startup ${JSON.stringify(sequence)}`, output.includes(sequence))
  })

  await step("a prompt streams a reply", async () => {
    await prompt(pty, "hello")
    await pty.waitFor(words("smoke-ok: hello"), 45_000)
  })
  checkArgv("first launch")

  await step("a mouse drag over the reply copies it through OSC 52", async () => {
    const row = pty
      .screen()
      .split("\n")
      .findIndex((line) => line.includes("smoke-ok: hello"))
    if (row < 0) throw new Error("the reply is not on screen")
    const column = pty.screen().split("\n")[row].indexOf("smoke-ok") + 1
    const mark = pty.output().length
    // SGR mouse: press, drag with the left button held, release; 1-based cells.
    pty.write(`\u001b[<0;${column};${row + 1}M`)
    pty.write(`\u001b[<32;${column + 14};${row + 1}M`)
    pty.write(`\u001b[<0;${column + 14};${row + 1}m`)
    await waitAfter(pty, mark, /\u001b\]52;c;[A-Za-z0-9+/=]+/, 10_000)
    const payload =
      pty
        .output()
        .slice(mark)
        .match(/\u001b\]52;c;([A-Za-z0-9+/=]+)/)?.[1] ?? ""
    check("the copied text is the dragged span", Buffer.from(payload, "base64").toString() === "smoke-ok: hello")
    // No escape to clear it: an escape read together with the next prompt's
    // first letter is alt+letter. The next key clears the selection anyway.
    await waitForSettled(pty)
  })

  await step("an approval appears inline and blocks the tool until answered (AE5)", async () => {
    await prompt(pty, "guard this")
    await pty.waitScreen("Allow once", 30_000)
    check("the permission request names the tool", pty.output().includes("touch smoke-guarded"))
    check("the tool waits for the answer", !(await Bun.file(path.join(project, "smoke-guarded")).exists()))
    pty.write("1")
    await pty.waitFor(words("allowed once"), 30_000)
    await pty.waitFor(words("tool said"), 30_000)
    check("the approved command ran", await Bun.file(path.join(project, "smoke-guarded")).exists())
  })

  await step("ctrl+c interrupts a stalled stream", async () => {
    await prompt(pty, "hang now")
    await pty.waitFor(words("working on it"), 30_000)
    pty.write("\u0003")
    await waitForSettled(pty)
    await prompt(pty, "after interrupt")
    await pty.waitFor(words("smoke-ok: after interrupt"), 45_000)
  })

  await step("a mermaid fence draws as a diagram", async () => {
    await prompt(pty, "draw a diagram")
    await pty.waitScreen(/│ Start ├─+▶│ Finish │/, 30_000)
    check("the fence source is replaced by the diagram", !pty.screen().includes("A[Start]"))
  })

  await step("enter opens the subagent's child session and escape returns to the parent (AE4)", async () => {
    await prompt(pty, "delegate this")
    await pty.waitScreen(/background sleeper/, 30_000)
    await pty.wait(500)
    const opened = pty.output().length
    // Down from an empty draft focuses the agent under the composer; enter
    // opens its child session.
    pty.write("\u001b[B")
    pty.write("\r")
    await waitAfter(pty, opened, /sleepy background job/, 15_000)
    check("the child shows a breadcrumb back to the parent", / › /.test(pty.screen()))
    pty.write("\u001b")
    // The screen, not the byte stream: an unchanged space between the words
    // is skipped by the cell diff, so the raw bytes need not hold the phrase.
    await pty.waitScreen(/delegate this/, 15_000)
    check("the parent page is back without the breadcrumb", !/ › .* › /.test(pty.screen()))
    await waitForSettled(pty)
  })

  await step("a workflow launches through its consent gate into the progress view (AE6)", async () => {
    pty.write("\u0017")
    // The first definition (the project's, listed before built-ins) is
    // launched without filtering: typed letters only filter the list.
    await pty.waitScreen("PTY smoke workflow", 15_000)
    await pty.wait(300)
    pty.write("\r")
    await pty.waitScreen("o once · a always · d deny", 15_000)
    check("the consent dialog lists the declared phases", pty.output().includes("Greet"))
    pty.write("o")
    // Mid-run: the drowsy Checker streams for ten seconds, holding the run in
    // its second phase with one of two agents done. The live line and the
    // progress header must report the same facts.
    await pty.wait(500)
    pty.write("\u001b")
    const facts = /smoke · Check · (1)\/(2) agents · \S+ (\d+)%/
    await pty.waitScreen(facts, 30_000)
    const live = pty.screen().match(facts)
    pty.write("\u0017")
    await pty.waitScreen(/smoke · running/, 15_000)
    await pty.wait(300)
    pty.write("\r")
    await pty.waitScreen(/[┌╭]─? workflow ─/, 15_000)
    await pty.waitScreen(facts, 15_000)
    const header = pty
      .screen()
      .split("\n")
      .filter((line) => line.includes("│"))
      .join("\n")
      .match(facts)
    check(
      "the live line and the progress header agree on phase, agents and percent",
      live !== null && header !== null && live.slice(1).join("/") === header.slice(1).join("/"),
      `live ${live?.[0]} header ${header?.[0]}`,
    )
    // Drill: select the Check phase, open its agents, then the agent's detail.
    pty.write("j")
    await pty.wait(200)
    pty.write("\r")
    await pty.waitScreen(/[┌╭]─? agents ─/, 15_000)
    await pty.waitScreen(/Checker/, 15_000)
    pty.write("\r")
    await pty.waitScreen(/[┌╭]─? agent ─/, 15_000)
    await pty.waitScreen(/drowsy workflow check/, 15_000)
    check("the agent detail shows its prompt", /prompt/.test(pty.screen()))
    for (let index = 0; index < 3; index += 1) {
      pty.write("\u001b")
      await pty.wait(300)
    }
    // The run joins the list above the definitions and finishes both agents.
    await pty.waitScreen(/smoke · done · .+ 2\/2 agents · 2 phases/, 60_000)
    pty.write("\r")
    await pty.waitScreen(/[┌╭]─? workflow ─/, 15_000)
    await pty.waitScreen(/Greet[\s\S]*Check/, 15_000)
    console.log(
      `     progress view:\n${pty
        .screen()
        .split("\n")
        .filter((line) => line.includes("│"))
        .join("\n")}`,
    )
    pty.write("\u001b")
    await pty.wait(300)
    pty.write("\u001b")
    await pty.wait(300)
  })

  await step("an idle client renders nothing and stays small", async () => {
    await pty.wait(1_500)
    const pid = Bun.spawnSync(["pgrep", "-f", "-n", binary], { stdout: "pipe" }).stdout.toString().trim()
    if (!pid) throw new Error("the client process was not found")
    // CPU seconds: /proc ticks on Linux (ps rounds to whole seconds there),
    // ps's centisecond `time` elsewhere.
    const sample = () => {
      const [time = "0", rss = "0"] = Bun.spawnSync(["ps", "-o", "time=,rss=", "-p", pid], { stdout: "pipe" })
        .stdout.toString()
        .trim()
        .split(/\s+/)
      const proc = `/proc/${pid}/stat`
      const stat = existsSync(proc) ? readFileSync(proc, "utf8") : ""
      const ticks = stat.slice(stat.lastIndexOf(")") + 2).split(" ")
      const cpu = stat
        ? (Number(ticks[11]) + Number(ticks[12])) / 100
        : time.split(":").reduce((total, part) => total * 60 + Number(part), 0)
      return { cpu, rss: Number(rss) }
    }
    const before = sample()
    const bytes = pty.output().length
    await pty.wait(3_000)
    const after = sample()
    const written = pty.output().length - bytes
    const cpu = ((after.cpu - before.cpu) / 3) * 100
    console.log(
      `     idle 3s: ${written} bytes written, cpu ${cpu.toFixed(1)}%, rss ${Math.round(after.rss / 1024)}MiB`,
    )
    check("no frame is written while idle", written === 0, `${written} bytes`)
    check("idle cpu stays under 5%", cpu < 5, `${cpu.toFixed(1)}%`)
    check("client rss stays under 80MiB", after.rss / 1024 < 80, `${after.rss}KiB`)
  })

  await step("ctrl+c on an idle empty prompt quits and restores the terminal", async () => {
    const code = await quit(pty)
    check("exit status is zero", code === 0, `exit ${code}`)
    const output = pty.output()
    for (const sequence of RESTORE_SEQUENCES) check(`restore ${JSON.stringify(sequence)}`, output.includes(sequence))
  })
}

// 2. A relaunch starts fresh; the switcher reaches the first session.
{
  const pty = launch(["--standalone"])
  await step("a relaunch starts on a fresh prompt", async () => {
    await pty.waitFor("›", 45_000)
    check("the previous transcript is not replayed", !words("smoke-ok: hello").test(pty.output()))
  })
  await step("a first prompt creates a second session", async () => {
    await prompt(pty, "second session")
    await pty.waitFor(words("smoke-ok: second session"), 45_000)
  })
  checkArgv("second launch")
  await step("the session switcher opens the first session", async () => {
    await pty.wait(500)
    pty.write("\u0013")
    await pty.wait(800)
    pty.write("\u001b[B")
    await pty.wait(300)
    pty.write("\r")
    await pty.waitFor(words("smoke-ok: hello"), 20_000)
  })
  await step("the second launch quits cleanly", async () => {
    const code = await quit(pty)
    check("exit status is zero", code === 0, `exit ${code}`)
  })
}

// 3. Reconnect: a separate server the client reaches with --server.
{
  const startServer = () =>
    Bun.spawn([process.execPath, "run", cli, "serve", "--port", String(serverPort), "--hostname", "127.0.0.1"], {
      cwd: project,
      env: environment,
      stdout: "ignore",
      stderr: "ignore",
    })
  const healthy = async () => {
    const start = Date.now()
    while (Date.now() - start < 30_000) {
      const ok = await fetch(`http://127.0.0.1:${serverPort}/api/info`, {
        headers: { authorization: `Basic ${btoa(`plasma:${secret}`)}` },
      })
        .then((response) => response.ok)
        .catch(() => false)
      if (ok) return
      await Bun.sleep(200)
    }
    throw new Error(`the server on ${serverPort} never answered`)
  }
  let server = startServer()
  let pty: Pty | undefined
  await step("the client attaches to a running server", async () => {
    await healthy()
    pty = launch(["--server", `http://127.0.0.1:${serverPort}`])
    await pty.waitFor("›", 45_000)
    await prompt(pty, "before drop")
    await pty.waitFor(words("smoke-ok: before drop"), 45_000)
  })
  checkArgv("attached launch")
  await step("a dropped server shows the connection as lost (AE10)", async () => {
    if (!pty) throw new Error("no client")
    const mark = pty.output().length
    server.kill()
    await server.exited
    await waitAfter(pty, mark, /connection lost|reconnecting|offline/, 30_000)
  })
  await step("the client reconnects and keeps working when the server returns (AE10)", async () => {
    if (!pty) throw new Error("no client")
    server = startServer()
    await healthy()
    await pty.wait(3_000)
    await prompt(pty, "after reconnect")
    await pty.waitFor(words("smoke-ok: after reconnect"), 60_000)
  })
  await step("the attached client quits cleanly", async () => {
    if (!pty) throw new Error("no client")
    const code = await quit(pty)
    check("exit status is zero", code === 0, `exit ${code}`)
  })
  server.kill()
  await server.exited
}

// 4. A stop signal (the CLI stopping the client for a reload) erases the
// inline viewport, so whatever the parent writes next starts on a clean row.
{
  current = startPty({
    command: [
      "sh",
      "-c",
      `"$0" run "$1" "$2" --standalone --inline; printf 'smoke-after-stop\\n'`,
      process.execPath,
      cli,
      project,
    ],
    cwd: project,
    cols,
    rows,
    tmux,
    environment,
  })
  const pty = current
  await step("a stopped inline client leaves no composer for the next writer", async () => {
    await pty.waitScreen("›", 45_000)
    pty.write("half typed draft")
    await pty.waitScreen("half typed draft", 10_000)
    const pid = Bun.spawnSync(["pgrep", "-f", "-n", binary], { stdout: "pipe" }).stdout.toString().trim()
    if (!pid) throw new Error("the client process was not found")
    process.kill(Number(pid), "SIGTERM")
    await pty.exited()
    const lines = pty.screen().split("\n")
    check("the draft is erased", !lines.some((line) => line.includes("half typed draft")), pty.screen())
    check(
      "the marker starts its own row",
      lines.some((line) => line.trimEnd() === "smoke-after-stop"),
      pty.screen(),
    )
    check(
      "no composer prompt is left behind",
      lines.filter((line) => line.includes("›") && !line.includes("plasma ·")).length === 0,
      pty.screen(),
    )
  })
}

await step("no credential appears in the logs or any file the run left", async () => {
  for (const name of ["tui.log", "plasma-local.log"]) {
    const text = await readLog(name)
    check(`${name} exists`, text.length > 0)
    check(`${name} has no password`, !text.includes(secret))
  }
  const files = (
    await Promise.all(
      [data, state, cache, tmp].map((dir) =>
        readdir(dir, { recursive: true, withFileTypes: true })
          .then((entries) =>
            entries.filter((entry) => entry.isFile()).map((entry) => path.join(entry.parentPath, entry.name)),
          )
          .catch(() => []),
      ),
    )
  ).flat()
  const leaks = (
    await Promise.all(
      files.map(async (file) => ((await readFile(file).catch(() => Buffer.alloc(0))).includes(secret) ? file : "")),
    )
  ).filter(Boolean)
  check(
    `${files.length} files in the data, state, cache and tmp trees have no password`,
    leaks.length === 0,
    leaks.join(", "),
  )
})

if (failures > 0) {
  console.error(`${failures} smoke checks failed`)
  process.exit(1)
}
console.log(`rust tui smoke passed (${tmux ? "tmux" : "plain terminal"})`)
