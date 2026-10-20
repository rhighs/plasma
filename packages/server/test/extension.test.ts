import fs from "node:fs/promises"
import path from "node:path"
import { expect, test } from "bun:test"
import { Extension } from "@supercode/plugin/extension"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { changeExtension, listExtensions } from "../src/extensions"

const host = "1.0.0"

async function pack(dir: string) {
  const src = path.join(dir, "src")
  await fs.mkdir(src, { recursive: true })
  await fs.writeFile(
    path.join(src, Extension.manifestFile),
    JSON.stringify({
      id: "acme.demo",
      name: "Demo",
      version: "1.0.0",
      description: "Demo pack",
      permissions: ["network"],
    }),
  )
  return src
}

test("lists an installed extension and reports status through enable and grant", async () => {
  await using tmp = await tmpdir()
  const root = path.join(tmp.path, "extensions")
  await Extension.install(root, await pack(tmp.path), host)

  const [first] = await listExtensions(root, host)
  expect(first).toMatchObject({
    id: "acme.demo",
    name: "Demo",
    description: "Demo pack",
    status: "disabled",
    requested: ["network"],
    grants: [],
  })

  const enabled = await changeExtension(root, host, "acme.demo", () => Extension.setEnabled(root, "acme.demo", true))
  expect(enabled.status).toBe("needs-grant")
  const granted = await changeExtension(root, host, "acme.demo", () => Extension.grant(root, "acme.demo", ["network"]))
  expect(granted.status).toBe("active")
  const revoked = await changeExtension(root, host, "acme.demo", () => Extension.revoke(root, "acme.demo", ["network"]))
  expect(revoked.status).toBe("needs-grant")
})

test("rejects unknown extensions and permissions the manifest does not request", async () => {
  await using tmp = await tmpdir()
  const root = path.join(tmp.path, "extensions")
  await Extension.install(root, await pack(tmp.path), host)
  await expect(
    changeExtension(root, host, "acme.demo", () => Extension.grant(root, "acme.demo", ["shell"])),
  ).rejects.toThrow("does not request shell")
  await expect(
    changeExtension(root, host, "acme.none", () => Extension.setEnabled(root, "acme.none", true)),
  ).rejects.toThrow()
})
