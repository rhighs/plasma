import { expect, test } from "bun:test"
import { createAppFixture } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"

for (const [width, height] of [
  [80, 30],
  [120, 36],
] as const) {
  test(`home shows the brand, location and examples above a bottom prompt at ${width}x${height}`, async () => {
    await using state = await tmpdir()
    await using setup = await createAppFixture({ width, height, state: state.path })
    const frame = await setup.waitForFrame((f) => f.includes("(main)") && f.includes("try"))
    console.log(`home ${width}x${height}\n${frame}`)
    const lines = frame.split("\n")
    const brand = lines.findIndex((line) => line.includes("◆"))
    const prompt = lines.findIndex(
      (line) =>
        line.includes("add retry to the fetcher") ||
        line.includes("/goal set all tests pass") ||
        line.includes("@ to reference a file") ||
        line.includes("ask anything"),
    )
    expect(brand).toBeGreaterThan(0)
    expect(prompt).toBeGreaterThan(brand)
    expect(prompt).toBeGreaterThan(height / 2)
    expect(frame).toContain("/workflow ultra <task>")
    expect(frame.toLowerCase()).not.toContain("opencode")
  })
}
