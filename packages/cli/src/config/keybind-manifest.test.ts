import { expect, test } from "bun:test"
import { manifest } from "./keybind"
import committed from "./keybind-manifest.json" with { type: "json" }

test("the committed keybind manifest matches the definitions", async () => {
  const generated = manifest()
  expect(committed).toEqual(JSON.parse(JSON.stringify(generated)))
  const source = await Bun.file(`${import.meta.dir}/keybind-manifest.json`).text()
  expect(source).toBe(JSON.stringify(generated, null, 2) + "\n")
})

test("every keybind has a stable id, a default and a description", () => {
  const generated = manifest()
  const ids = generated.keybinds.map((keybind) => keybind.id)
  expect(new Set(ids).size).toBe(ids.length)
  expect(generated.leader).toBe("ctrl+x")
  expect(generated.keybinds.every((keybind) => keybind.id.length > 0)).toBe(true)
  expect(generated.keybinds.every((keybind) => keybind.description.length > 0)).toBe(true)
  expect(generated.keybinds.every((keybind) => keybind.default !== undefined)).toBe(true)
  expect(generated.keybinds.some((keybind) => keybind.reserved === true)).toBe(true)
})
