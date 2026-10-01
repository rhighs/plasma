import { expect, test } from "bun:test"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { mkdir, writeFile } from "node:fs/promises"
import path from "node:path"
import { allThemes, builtinTheme, hasTheme, parseTheme, resolveTheme, setCustomThemes, themeName } from "../src/theme"
import { discoverThemes } from "../src/theme/discovery"
import { configDirectories } from "../src/util/config-directories"
import { tmpdir } from "./fixture/fixture"
import { supercodeV1, supercodeV2 } from "./fixture/themes"

test("rejects unrecognized theme structures", () => {
  expect(() => parseTheme({})).toThrow()
  expect(() => parseTheme({ version: 3 })).toThrow("Invalid theme")
})

test("registers the darkened pair as native V2 themes", () => {
  expect(allThemes()["darkened"]).toBe(builtinTheme("darkened"))
  expect(allThemes()["brightened"]).toBe(builtinTheme("brightened"))
  expect(parseTheme(builtinTheme("darkened")).base).toBeDefined()
})

test.each([
  ["darkened", "dark"],
  ["brightened", "light"],
] as const)("resolves semantic visual roles in the %s default", (name, mode) => {
  const theme = resolveThemeDocument(builtinTheme(name), mode)

  expect(theme.text.identity).toBe(theme.hue.accent[200])
  expect(theme.text.activity).toBe(theme.hue.interactive[200])
  expect(theme.text.attention).toBe(theme.text.identity)
  expect(theme.surface("dialog").text.identity).toBe(theme.text.identity)
})

test("maps the removed supercode theme names to darkened and brightened", () => {
  expect(themeName("supercode-dark")).toBe("darkened")
  expect(themeName("supercode-light")).toBe("brightened")
  expect(themeName("dracula")).toBe("dracula")
  expect(themeName("missing-theme")).toBe("missing-theme")
  setCustomThemes({ "supercode-dark": supercodeV2 })
  expect(themeName("supercode-dark")).toBe("supercode-dark")
  setCustomThemes({})
})

test("detects V1 themes from their theme field and caches migrations", () => {
  const unversioned = structuredClone(supercodeV1)
  const explicit = { ...structuredClone(supercodeV1), version: 1 }
  const first = parseTheme(unversioned, "unversioned")
  const second = parseTheme(explicit, "explicit")

  expect(first.base).toBeDefined()
  expect(second.base).toBeDefined()
  expect(parseTheme(unversioned, "unversioned")).toBe(first)
  expect(parseTheme(explicit, "explicit")).toBe(second)
})

test("decodes native V2 themes lazily once", () => {
  const source = {
    base: supercodeV2.base,
    light: { ...supercodeV2.light, categorical: ["red"] },
  } as const

  const document = parseTheme(source)
  expect(document.light?.categorical).toEqual(["red"])
  expect(parseTheme(source)).toBe(document)
})

test("rejects invalid V2 themes when parsing", () => {
  expect(() => parseTheme({ light: { categorical: [] } }, "invalid-v2")).toThrow("Invalid theme: invalid-v2")
})

test("rejects invalid V1 themes when parsing", () => {
  const source = structuredClone(supercodeV1)
  source.defs = { ...source.defs, one: "two", two: "one" }
  source.theme.primary = "one"

  expect(() => parseTheme(source)).toThrow("Circular color reference")
})

test("replacement sources receive independent parse caches", () => {
  const first = structuredClone(supercodeV1)
  const second = structuredClone(supercodeV1)
  second.theme.primary = "#123456"

  const previous = parseTheme(first)
  const next = parseTheme(second)
  expect(next).not.toBe(previous)
  expect(parseTheme(second)).toBe(next)
})

test("hasTheme checks theme presence", () => {
  expect(hasTheme("missing-theme")).toBe(false)
  expect(hasTheme("darkened")).toBe(true)
  expect(hasTheme("catppuccin-mocha")).toBe(true)
  expect(hasTheme("supercode-dark")).toBe(false)
  expect(hasTheme("supercode")).toBe(false)
})

test("resolveTheme rejects circular color refs", () => {
  const item = structuredClone(supercodeV1)
  item.defs = { ...item.defs, one: "two", two: "one" }
  item.theme.primary = "one"
  expect(() => resolveTheme(item, "dark")).toThrow("Circular color reference")
})

test("resolveTheme preserves full theme numeric color and marker semantics", () => {
  const item = structuredClone(supercodeV1)
  item.theme.primary = 6
  delete item.theme.selectedListItemText

  const theme = resolveTheme(item, "dark")
  expect(theme.primary.intent).toBe("rgb")
  expect(theme.selectedListItemText).toBe(theme.background)
  expect(theme._hasSelectedListItemText).toBe(false)
})

test("custom theme precedence follows directory order", async () => {
  await using tmp = await tmpdir()
  const global = path.join(tmp.path, "global")
  const project = path.join(tmp.path, "project")
  await mkdir(path.join(global, "themes"), { recursive: true })
  await mkdir(path.join(project, "themes"), { recursive: true })
  await writeFile(path.join(global, "themes", "custom.json"), JSON.stringify({ source: "global" }))
  await writeFile(path.join(project, "themes", "custom.json"), JSON.stringify({ source: "project" }))

  await expect(discoverThemes([global, project])).resolves.toEqual({ custom: { source: "project" } })
})

test("theme directories include global config before project directories", async () => {
  await using tmp = await tmpdir()
  const global = path.join(tmp.path, "global")
  const project = path.join(tmp.path, "repo", "package")
  await mkdir(path.join(global, "themes"), { recursive: true })
  await mkdir(path.join(project, ".supercode", "themes"), { recursive: true })
  await writeFile(path.join(global, "themes", "global.json"), JSON.stringify({ source: "global" }))
  await writeFile(path.join(project, ".supercode", "themes", "project.json"), JSON.stringify({ source: "project" }))

  await expect(discoverThemes(configDirectories(global, project))).resolves.toEqual({
    global: { source: "global" },
    project: { source: "project" },
  })
})
