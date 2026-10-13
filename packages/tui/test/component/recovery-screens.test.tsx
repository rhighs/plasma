/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { ConfigProvider } from "../../src/config"
import { ErrorComponent } from "../../src/component/error-component"
import { PluginRouteMissing } from "../../src/component/plugin-route-missing"
import { ExitProvider } from "../../src/context/exit"
import { TuiAppProvider } from "../../src/context/runtime"
import { ThemeProvider } from "../../src/context/theme"
import { emptyThemeSource } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

test("fatal errors use the flat recovery layout and keep keyboard actions", async () => {
  let resets = 0
  let exits = 0
  const reports: string[] = []
  const app = await testRender(
    () => (
      <TestTuiContexts
        clipboard={{
          async read() {
            return undefined
          },
          async write(value) {
            reports.push(value)
            return "copied"
          },
        }}
      >
        <TuiAppProvider value={{ name: "supercode", version: "2.0.18", channel: "test" }}>
          <ExitProvider exit={() => exits++}>
            <ErrorComponent error={new Error("Provider exploded")} reset={() => resets++} />
          </ExitProvider>
        </TuiAppProvider>
      </TestTuiContexts>
    ),
    { width: 120, height: 24 },
  )
  try {
    const frame = await app.waitForFrame((value) => value.includes("Provider exploded"))
    expect(frame).toContain("› supercode · 2.0.18")
    expect(frame).toContain("c copy report · r restart · q quit")
    expect(frame).toContain("details")
    expect(
      frame
        .split("\n")
        .find((line) => line.includes("─"))
        ?.trim(),
    ).toBe("─".repeat(84))
    expect(
      frame
        .split("\n")
        .find((line) => line.includes("› supercode"))
        ?.startsWith("  ›"),
    ).toBe(true)

    app.mockInput.pressKey("c")
    await app.waitForFrame((value) => value.includes("c ✓ copied"))
    expect(reports).toHaveLength(1)
    expect(reports[0]).toContain("TUI crash: Provider exploded")

    app.mockInput.pressArrow("right")
    app.mockInput.pressEnter()
    expect(resets).toBe(1)

    app.mockInput.pressKey("q")
    expect(exits).toBe(1)
  } finally {
    app.renderer.destroy()
  }
})

test("missing plugin routes identify the route and return home", async () => {
  let homes = 0
  const app = await testRender(
    () => (
      <TestTuiContexts>
        <ConfigProvider config={createTuiResolvedConfig()}>
          <ThemeProvider source={emptyThemeSource}>
            <PluginRouteMissing id="example" name="overview" onHome={() => homes++} />
          </ThemeProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 120, height: 18 },
  )
  try {
    const frame = await app.waitForFrame((value) => value.includes("plugin route unavailable"))
    expect(frame).toContain("› supercode")
    expect(frame).toContain("example/overview")
    expect(frame).toContain("the plugin for this view is not installed, disabled, or failed to load")
    expect(frame).toContain("enter return home")
    expect(
      frame
        .split("\n")
        .find((line) => line.includes("─"))
        ?.trim(),
    ).toBe("─".repeat(72))
    expect(
      frame
        .split("\n")
        .find((line) => line.includes("› supercode"))
        ?.startsWith("  ›"),
    ).toBe(true)

    app.mockInput.pressEnter()
    expect(homes).toBe(1)
  } finally {
    app.renderer.destroy()
  }
})
