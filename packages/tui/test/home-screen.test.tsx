import { expect, test } from "bun:test"
import { contentRow, createAppFixture } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"
import { wordmark } from "../src/logo"

for (const [width, height] of [
  [80, 30],
  [120, 36],
] as const) {
  test(`home shows only a bottom prompt with no logo at ${width}x${height}`, async () => {
    await using state = await tmpdir()
    await using setup = await createAppFixture({ width, height, state: state.path })
    const frame = await setup.waitForFrame((f) => /^(?:\s*│)?\s*› /m.test(f))
    console.log(`home ${width}x${height}\n${frame}`)
    // Read the frame as the content area sees it: the session sidebar is not the home screen.
    const lines = frame.split("\n").map(contentRow)
    const prompt = lines.findIndex((line) => line.trimStart().startsWith("› "))
    const first = lines.findIndex((line) => line.trim() !== "")
    expect(prompt).toBeGreaterThan(height - 8)
    expect(first).toBe(prompt - 1)
    expect(lines[first]).toMatch(/^\s*─+\s*$/)
    for (const row of wordmark.filter((row) => row.trim())) expect(frame).not.toContain(row.trim())
    expect(frame).not.toMatch(/› supercode/)
    expect(frame).not.toMatch(/\btry  /)
    expect(frame).not.toMatch(/\btip  /)
    expect(frame.toLowerCase()).not.toContain("opencode")
  })
}
