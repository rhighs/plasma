import { expect, test } from "bun:test"
import { selectTheme, selectThemeMode, supportsThemeMode, themeModes } from "@supercode/theme/tui"
import { supercodeV2 } from "../../fixture/themes"

test("selects complete light and dark themes independently", () => {
  const light = selectTheme(supercodeV2, "light")
  const dark = selectTheme(supercodeV2, "dark")
  expect(selectTheme(supercodeV2)).toEqual(light)
  expect(light.hue).toEqual(supercodeV2.light.hue)
  expect(dark.text).toEqual(supercodeV2.base.text)
  expect(dark.hue).toEqual(supercodeV2.dark.hue)
  expect(selectThemeMode(supercodeV2, "dark")).toEqual({ theme: dark, mode: "dark" })
})

test("selects the available mode when the requested mode is missing", () => {
  const lightOnly = { base: supercodeV2.base, light: supercodeV2.light } as const
  const darkOnly = { base: supercodeV2.base, dark: supercodeV2.dark } as const

  expect(themeModes(lightOnly)).toEqual(["light"])
  expect(themeModes(darkOnly)).toEqual(["dark"])
  expect(supportsThemeMode(lightOnly, "light")).toBeTrue()
  expect(supportsThemeMode(lightOnly, "dark")).toBeFalse()
  expect(selectThemeMode(lightOnly, "dark")).toEqual({ theme: selectTheme(supercodeV2, "light"), mode: "light" })
  expect(selectThemeMode(darkOnly, "light")).toEqual({ theme: selectTheme(supercodeV2, "dark"), mode: "dark" })
})
