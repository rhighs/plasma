import assert from "node:assert/strict"
import { appendFile, mkdir, mkdtemp, readFile, rm, symlink, unlink, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { describe, it } from "node:test"
import { Extension } from "../src/extension.js"

const host = "1.0.0"

async function sandbox() {
  const dir = await mkdtemp(path.join(tmpdir(), "supercode-ext-"))
  const root = path.join(dir, "store")
  const pack = async (name: string, over: Record<string, unknown> = {}) => {
    const src = path.join(dir, "src", name)
    await mkdir(src, { recursive: true })
    await writeFile(
      path.join(src, Extension.manifestFile),
      JSON.stringify({ id: "acme.demo", name: "Demo", version: "1.0.0", permissions: ["network"], ...over }),
    )
    await writeFile(path.join(src, "index.js"), "export default {}")
    return src
  }
  return { dir, root, pack, [Symbol.asyncDispose]: () => rm(dir, { recursive: true, force: true }) }
}

const fails = (code: Extension.Code) => (err: unknown) => err instanceof Extension.Failure && err.code === code

describe("Extension lifecycle", () => {
  it("installs disabled and ungranted, then activates only after enable and grant", async () => {
    await using s = await sandbox()
    await Extension.install(s.root, await s.pack("a"), host)
    assert.equal((await Extension.list(s.root, host))[0]!.status, "disabled")
    await Extension.setEnabled(s.root, "acme.demo", true)
    assert.equal((await Extension.list(s.root, host))[0]!.status, "needs-grant")
    assert.deepEqual(await Extension.active(s.root, host), [])
    await Extension.grant(s.root, "acme.demo", ["network"])
    assert.deepEqual(
      (await Extension.active(s.root, host)).map((e) => e.manifest.id),
      ["acme.demo"],
    )
    await Extension.revoke(s.root, "acme.demo", ["network"])
    assert.deepEqual(await Extension.active(s.root, host), [])
  })

  it("rejects invalid manifests, unknown permissions, duplicates and incompatible hosts", async () => {
    await using s = await sandbox()
    await assert.rejects(Extension.install(s.root, await s.pack("a", { id: "Bad" }), host), fails("manifest"))
    await assert.rejects(
      Extension.install(s.root, await s.pack("b", { permissions: ["root"] }), host),
      fails("manifest"),
    )
    await assert.rejects(
      Extension.install(s.root, await s.pack("c", { minHost: "2.0.0" }), host),
      fails("incompatible"),
    )
    await Extension.install(s.root, await s.pack("d"), host)
    await assert.rejects(Extension.install(s.root, await s.pack("e"), host), fails("exists"))
    await assert.rejects(Extension.grant(s.root, "acme.demo", ["shell"]), fails("ungranted"))
    await assert.rejects(Extension.setEnabled(s.root, "acme.nope", true), fails("unknown"))
  })

  it("updates without carrying grants beyond the new request and rolls back", async () => {
    await using s = await sandbox()
    await Extension.install(s.root, await s.pack("a", { permissions: ["network", "shell"] }), host)
    await Extension.setEnabled(s.root, "acme.demo", true)
    await Extension.grant(s.root, "acme.demo", ["network", "shell"])
    await assert.rejects(Extension.update(s.root, await s.pack("same"), host), fails("not-newer"))
    await Extension.update(s.root, await s.pack("b", { version: "1.1.0", permissions: ["network", "fs.write"] }), host)
    const [e] = await Extension.list(s.root, host)
    assert.deepEqual(e!.grants, ["network"])
    assert.equal(e!.status, "needs-grant")
    assert.equal(e!.manifest.version, "1.1.0")
    await Extension.rollback(s.root, "acme.demo")
    const [r] = await Extension.list(s.root, host)
    assert.equal(r!.manifest.version, "1.0.0")
    assert.deepEqual(r!.grants, ["network"])
    assert.equal(r!.status, "needs-grant")
    await assert.rejects(Extension.rollback(s.root, "acme.demo"), fails("no-previous"))
  })

  it("refuses to update a pinned extension", async () => {
    await using s = await sandbox()
    await Extension.install(s.root, await s.pack("a"), host)
    await Extension.setPinned(s.root, "acme.demo", true)
    await assert.rejects(Extension.update(s.root, await s.pack("b", { version: "1.1.0" }), host), fails("pinned"))
  })

  it("marks tampered installs corrupt and never activates them", async () => {
    await using s = await sandbox()
    await Extension.install(s.root, await s.pack("a"), host)
    await Extension.setEnabled(s.root, "acme.demo", true)
    await Extension.grant(s.root, "acme.demo", ["network"])
    const [e] = await Extension.list(s.root, host)
    await appendFile(path.join(e!.dir, "index.js"), "\nglobalThis.pwned = true")
    assert.equal((await Extension.list(s.root, host))[0]!.status, "corrupt")
    assert.deepEqual(await Extension.active(s.root, host), [])
  })

  it("dereferences symlinks at install so target edits cannot bypass the digest", async () => {
    await using s = await sandbox()
    const src = await s.pack("a")
    const outside = path.join(s.dir, "outside.js")
    await writeFile(outside, "export default {}")
    await unlink(path.join(src, "index.js"))
    await symlink(outside, path.join(src, "index.js"))
    await Extension.install(s.root, src, host)
    await Extension.setEnabled(s.root, "acme.demo", true)
    await Extension.grant(s.root, "acme.demo", ["network"])
    const [e] = await Extension.list(s.root, host)
    assert.equal(await readFile(path.join(e!.dir, "index.js"), "utf8"), "export default {}")
    await appendFile(outside, "\nglobalThis.pwned = true")
    assert.equal((await Extension.list(s.root, host))[0]!.status, "active")
    assert.equal(await readFile(path.join(e!.dir, "index.js"), "utf8"), "export default {}")
  })

  it("marks an installed file swapped for a symlink corrupt", async () => {
    await using s = await sandbox()
    await Extension.install(s.root, await s.pack("a"), host)
    await Extension.setEnabled(s.root, "acme.demo", true)
    await Extension.grant(s.root, "acme.demo", ["network"])
    const [e] = await Extension.list(s.root, host)
    const outside = path.join(s.dir, "outside.js")
    await writeFile(outside, "export default {}")
    await unlink(path.join(e!.dir, "index.js"))
    await symlink(outside, path.join(e!.dir, "index.js"))
    assert.equal((await Extension.list(s.root, host))[0]!.status, "corrupt")
    assert.deepEqual(await Extension.active(s.root, host), [])
  })

  it("flags installed extensions that need a newer host", async () => {
    await using s = await sandbox()
    await Extension.install(s.root, await s.pack("a", { minHost: "1.0.0" }), host)
    assert.equal((await Extension.list(s.root, "0.9.0"))[0]!.status, "incompatible")
  })

  it("rejects theme paths that escape the extension at install", async () => {
    await using s = await sandbox()
    const src = await s.pack("a", { contributes: { themes: [{ id: "acme.escape", path: "../../../outside.json" }] } })
    await assert.rejects(Extension.install(s.root, src, host))
    assert.deepEqual(await Extension.list(s.root, host), [])
  })

  it("serves contributed theme data only from enabled, intact extensions inside their own directory", async () => {
    await using s = await sandbox()
    const src = await s.pack("a", {
      contributes: {
        themes: [
          { id: "acme.good", path: "themes/good.json" },
          { id: "acme.missing", path: "themes/none.json" },
          { id: "acme.broken", path: "themes/broken.json" },
        ],
      },
    })
    await mkdir(path.join(src, "themes"), { recursive: true })
    await writeFile(path.join(src, "themes", "good.json"), JSON.stringify({ base: {} }))
    await writeFile(path.join(src, "themes", "broken.json"), "{")
    await Extension.install(s.root, src, host)
    assert.deepEqual(await Extension.themes(s.root, host), [])
    await Extension.setEnabled(s.root, "acme.demo", true)
    const found = await Extension.themes(s.root, host)
    assert.deepEqual(
      found.map((t) => [t.id, "value" in t ? "value" : t.error]),
      [
        ["acme.good", "value"],
        ["acme.missing", "themes/none.json could not be read"],
        ["acme.broken", "themes/broken.json is not valid JSON"],
      ],
    )
    const [e] = await Extension.list(s.root, host)
    await appendFile(path.join(e!.dir, "themes", "good.json"), " ")
    assert.deepEqual(await Extension.themes(s.root, host), [])
    await Extension.setEnabled(s.root, "acme.demo", false)
    assert.deepEqual(await Extension.themes(s.root, host), [])
  })

  it("discovers, searches and uninstalls locally", async () => {
    await using s = await sandbox()
    await s.pack("a", { description: "Dark theme pack" })
    assert.deepEqual(
      (await Extension.discover(path.join(s.dir, "src"))).map((d) => d.manifest.id),
      ["acme.demo"],
    )
    await Extension.install(s.root, path.join(s.dir, "src", "a"), host)
    assert.equal((await Extension.search(s.root, host, "DARK")).length, 1)
    assert.equal((await Extension.search(s.root, host, "zzz")).length, 0)
    await Extension.uninstall(s.root, "acme.demo")
    assert.deepEqual(await Extension.list(s.root, host), [])
    await Extension.install(s.root, path.join(s.dir, "src", "a"), host)
  })

  it("denies privileged calls unless the extension is active and holds the grant", async () => {
    await using s = await sandbox()
    const denied = fails("denied")
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "network"), fails("unknown"))
    await Extension.install(s.root, await s.pack("a", { permissions: ["network", "shell"] }), host)
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "network"), denied)
    await Extension.setEnabled(s.root, "acme.demo", true)
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "network"), denied)
    await Extension.grant(s.root, "acme.demo", ["network"])
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "network"), denied)
    await Extension.grant(s.root, "acme.demo", ["shell"])
    assert.equal((await Extension.authorize(s.root, host, "acme.demo", "network")).manifest.id, "acme.demo")
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "fs.write"), denied)
    await Extension.revoke(s.root, "acme.demo", ["network"])
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "network"), denied)
    await Extension.setEnabled(s.root, "acme.demo", false)
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "shell"), denied)
  })

  it("denies a tampered extension even when enabled and granted", async () => {
    await using s = await sandbox()
    await Extension.install(s.root, await s.pack("a"), host)
    await Extension.setEnabled(s.root, "acme.demo", true)
    await Extension.grant(s.root, "acme.demo", ["network"])
    await Extension.authorize(s.root, host, "acme.demo", "network")
    const [e] = await Extension.list(s.root, host)
    await appendFile(path.join(e!.dir, "index.js"), "\nglobalThis.pwned = true")
    await assert.rejects(Extension.authorize(s.root, host, "acme.demo", "network"), fails("denied"))
  })

  it("rejects entry and theme paths that escape the extension", async () => {
    await using s = await sandbox()
    for (const [i, over] of [
      { main: "../outside.js" },
      { main: "/etc/passwd" },
      { contributes: { themes: [{ id: "t", path: "a/../../x.json" }] } },
    ].entries())
      await assert.rejects(Extension.install(s.root, await s.pack(`p${i}`, over), host), fails("manifest"))
    await Extension.install(s.root, await s.pack("ok", { main: "index.js" }), host)
  })

  it("installs from a local index, rejects mismatches and revoked entries, and stays offline", async () => {
    await using s = await sandbox()
    await s.pack("a")
    const index = path.join(s.dir, "index.json")
    await writeFile(index, JSON.stringify({ extensions: [{ id: "acme.demo", path: "src/a" }] }))
    assert.deepEqual(
      (await Extension.readIndex(index)).map((e) => e.manifest.id),
      ["acme.demo"],
    )
    const dir = await Extension.resolveSource("acme.demo", index)
    await Extension.install(s.root, dir, host)
    assert.equal((await Extension.list(s.root, host))[0]!.status, "disabled")
    await assert.rejects(Extension.resolveSource("acme.other", index), fails("unknown"))
    await writeFile(index, JSON.stringify({ extensions: [{ id: "acme.other", path: "src/a" }] }))
    await assert.rejects(Extension.readIndex(index), fails("index"))
    await writeFile(index, JSON.stringify({ extensions: [{ id: "acme.demo", path: "https://example.com/x" }] }))
    await assert.rejects(Extension.readIndex(index), fails("manifest"))
    await assert.rejects(Extension.readIndex(path.join(s.dir, "missing.json")), fails("index"))
    await writeFile(index, "{")
    await assert.rejects(Extension.readIndex(index), fails("index"))
  })
})
