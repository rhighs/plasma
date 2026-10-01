import { unescape } from "./mailbox"

/** A channel post's text without the `<post>` envelope its recipient's model reads. */
export const channelText = (text: string) => {
  const body = /^<post [^>]*>\n([\s\S]*)\n<\/post>$/.exec(text)?.[1]
  if (body === undefined) return text
  return unescape(body)
}
