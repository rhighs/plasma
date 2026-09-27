import { expect, test } from "bun:test"
import { TreeSitterClient } from "@opentui/core"
import { tmpdir } from "./fixture/fixture"

test("a language without a bundled grammar renders plain instead of downloading one", async () => {
  // The session route used to register remote grammars as an import side effect.
  await import("../src/routes/session")
  await using dir = await tmpdir()
  const client = new TreeSitterClient({ dataPath: dir.path })
  try {
    expect(await client.highlightOnce("def main():\n    return 1\n", "python")).toMatchObject({
      warning: "No parser available for filetype python",
    })
    expect((await client.highlightOnce("const a = 1", "typescript")).highlights?.length).toBeGreaterThan(0)
  } finally {
    await client.destroy()
  }
})
