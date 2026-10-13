/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { ConfigProvider } from "../../src/config"
import { Reconnecting } from "../../src/component/reconnecting"
import { SystemStatus } from "../../src/component/system-status"
import { ThemeProvider } from "../../src/context/theme"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { builtinTheme } from "../../src/theme"

test("system progress uses one flat, bottom-stacked Supercode status grammar", async () => {
  await using temporary = await tmpdir()
  const app = await testRender(
    () => (
      <TestTuiContexts directory={temporary.path} paths={{ state: temporary.path }}>
        <ConfigProvider config={createTuiResolvedConfig({ animations: false })}>
          <ThemeProvider source={emptyThemeSource}>
            <box width="100%" height="100%">
              <text>workspace remains visible</text>
              <SystemStatus label="migrating" detail="sessions · 3/10" slot={2} />
              <SystemStatus label="loading plugins" slot={1} />
              <Reconnecting />
            </box>
          </ThemeProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 60, height: 12 },
  )

  try {
    app.renderer.start()
    const frame = await app.waitForFrame((value) => value.includes("› reconnecting"))
    const lines = frame.split("\n")
    const migration = lines.findIndex((line) => line.includes("› migrating · sessions · 3/10"))
    const loading = lines.findIndex((line) => line.includes("› loading plugins"))
    const reconnecting = lines.findIndex((line) => line.includes("› reconnecting"))

    expect(frame).toContain("workspace remains visible")
    expect(migration).toBeGreaterThan(0)
    expect(loading).toBeGreaterThan(migration)
    expect(reconnecting).toBeGreaterThan(loading)
    expect(lines[reconnecting]).toContain("server unavail")
    expect(lines[migration - 1]?.trim()).toBe("─".repeat(60))
    expect(lines[loading - 1]?.trim()).toBe("─".repeat(60))
    expect(lines[reconnecting - 1]?.trim()).toBe("─".repeat(60))
    expect(frame).not.toContain("┃")
    expect(
      app
        .captureSpans()
        .lines.flatMap((line) => line.spans)
        .find((span) => span.text.includes("› migrating"))
        ?.fg.toInts(),
    ).toEqual(resolveThemeDocument(builtinTheme("darkened"), "dark").text.feedback.info.base.toInts())
  } finally {
    app.renderer.destroy()
  }
})
