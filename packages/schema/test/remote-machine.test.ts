import { expect, test } from "bun:test"
import { DateTime, Schema } from "effect"
import { RemoteMachine } from "../src/remote-machine.js"

/**
 * The machine record carries the account's content policy: a client reads
 * `metadata_only` to render "content unavailable by policy" rather than an
 * empty transcript, and the control plane reads the same field before it
 * decides to relay a content-bearing method.
 */
test("RemoteMachine.Info carries the metadata-only policy", () => {
  const encode = Schema.encodeSync(RemoteMachine.Info)
  const decode = Schema.decodeUnknownSync(RemoteMachine.Info)

  const encoded = encode({
    id: RemoteMachine.ID.make("mch_test"),
    name: "studio",
    hostname: "studio.local",
    generation: 3,
    status: "online",
    metadata_only: true,
    created: DateTime.makeUnsafe(1_700_000_000_000),
  })

  expect(encoded.metadata_only).toBe(true)
  expect(decode(encoded).metadata_only).toBe(true)

  const { metadata_only: _metadataOnly, ...withoutPolicy } = encoded
  expect(() => decode(withoutPolicy)).toThrow()
})
