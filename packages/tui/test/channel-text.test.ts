import { expect, test } from "bun:test"
import { channelText } from "../src/util/channel"

test("unwraps and unescapes the channel post envelope", () => {
  expect(channelText('<post channel="#tree" id="chp_1" from="user" seq="3">\nship &lt;it&gt; &amp; &quot;go&quot;\n</post>')).toBe(
    'ship <it> & "go"',
  )
  expect(channelText("plain")).toBe("plain")
})
