import { expect, test } from "bun:test"
import path from "node:path"

// A PTY that answers like a Kitty-capable terminal, so the renderer negotiates the protocol for real.
async function run(setting: "on" | "off") {
  const chunks: string[] = []
  const child = Bun.spawn([process.execPath, path.join(import.meta.dir, "../fixture/kitty-renderer.ts"), setting], {
    cwd: path.join(import.meta.dir, "../.."),
    env: { ...process.env, TERM: "xterm-kitty" },
    terminal: {
      cols: 40,
      rows: 10,
      data(terminal, data) {
        const text = Buffer.from(data).toString()
        chunks.push(text)
        if (text.includes("\x1b[?u")) terminal.write("\x1b[?0u")
        if (text.includes("\x1b[c")) terminal.write("\x1b[?62;22c")
      },
    },
  })
  await child.exited
  const output = chunks.join("")
  const [startup, toggled, restored] = output.split(/@@(?:started|toggled|restored)@@/)
  const keyboard = (text = "") => [...text.matchAll(/\x1b\[(?:[<>]\d*u|>4;\d+m)/g)].map((match) => match[0])
  return { startup: keyboard(startup), toggled: keyboard(toggled), restored: keyboard(restored) }
}

test.skipIf(process.platform === "win32")(
  "kitty keyboard on pushes the protocol at startup and pops or pushes it when toggled live",
  async () => {
    const result = await run("on")
    expect(result.startup).toContain("\x1b[>5u")
    expect(result.toggled).toEqual(["\x1b[<u"])
    expect(result.restored).toEqual(["\x1b[>5u"])
  },
  20_000,
)

test.skipIf(process.platform === "win32")(
  "kitty keyboard off keeps the modifyOtherKeys fallback at startup and can be turned on live",
  async () => {
    const result = await run("off")
    expect(result.startup).toContain("\x1b[>4;1m")
    expect(result.startup.filter((sequence) => /^\x1b\[>\d+u$/.test(sequence))).toEqual([])
    expect(result.toggled).toEqual(["\x1b[>5u"])
    expect(result.restored).toEqual(["\x1b[<u"])
  },
  20_000,
)
