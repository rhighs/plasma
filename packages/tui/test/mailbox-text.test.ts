import { expect, test } from "bun:test"
import { mailboxText } from "../src/util/mailbox"

test("unwraps the mailbox envelope", () => {
  expect(
    mailboxText('<message id="mbx_1" from="workflow:wfr_1" kind="result">\nUltra finished\n- Plan: small\n</message>'),
  ).toBe("Ultra finished\n- Plan: small")
  expect(mailboxText("plain")).toBe("plain")
})

test("unescapes the envelope text", () => {
  expect(
    mailboxText(
      '<message id="mbx_1" from="ses_1" kind="message">\na &lt;/message&gt; &amp;lt; &quot;b&quot;\n</message>',
    ),
  ).toBe('a </message> &lt; "b"')
})
