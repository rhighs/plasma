/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { expect, test } from "bun:test"
import { ConfigProvider } from "../../src/config"
import { Row } from "../../src/component/settings/rows"
import { ThemeProvider } from "../../src/context/theme"
import { builtinTheme } from "../../src/theme"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

test("active settings rows use the paired focused foreground in Solarized Light", async () => {
  await using temporary = await tmpdir()
  const theme = resolveThemeDocument(builtinTheme("solarized-light"), "light")
  const app = await testRender(
    () => (
      <TestTuiContexts directory={temporary.path} paths={{ state: temporary.path }}>
        <ConfigProvider config={createTuiResolvedConfig({ theme: { name: "solarized-light" } })}>
          <ThemeProvider source={emptyThemeSource}>
            <Row label="Active setting" value="enabled" width={20} active />
          </ThemeProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 60, height: 3 },
  )

  try {
    app.renderer.start()
    await app.waitForFrame((frame) => frame.includes("Active setting"))
    const spans = app.captureSpans().lines.flatMap((line) => line.spans)
    const label = spans.find((span) => span.text.includes("Active setting"))
    const value = spans.find((span) => span.text.includes("enabled"))

    expect(label?.fg.toInts()).toEqual(theme.text.action.primary.focused.toInts())
    expect(value?.fg.toInts()).toEqual(theme.text.action.primary.focused.toInts())
    expect(label?.bg.toInts()).toEqual(theme.background.action.primary.focused.toInts())
  } finally {
    app.renderer.destroy()
  }
})
