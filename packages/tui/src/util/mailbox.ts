/** A mailbox message's text without the `<message>` envelope its recipient's model reads. */
export const mailboxText = (text: string) => {
  const body = /^<message [^>]*>\n([\s\S]*)\n<\/message>$/.exec(text)?.[1]
  if (body === undefined) return text
  return unescape(body)
}

export const unescape = (text: string) =>
  text.replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&quot;", '"').replaceAll("&amp;", "&")
