/** A mailbox message's text without the `<message>` envelope its recipient's model reads. */
export const mailboxText = (text: string) => /^<message [^>]*>\n([\s\S]*)\n<\/message>$/.exec(text)?.[1] ?? text
