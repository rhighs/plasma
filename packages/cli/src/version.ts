declare const SUPERCODE_VERSION: string
declare const SUPERCODE_CHANNEL: string
declare const SUPERCODE_ARTIFACT: string

const version = typeof SUPERCODE_VERSION === "string" ? SUPERCODE_VERSION : "local"
const channel = typeof SUPERCODE_CHANNEL === "string" ? SUPERCODE_CHANNEL : "local"
const artifact = typeof SUPERCODE_ARTIFACT === "string" ? SUPERCODE_ARTIFACT : "cli"

export { version as SUPERCODE_VERSION, channel as SUPERCODE_CHANNEL, artifact as SUPERCODE_ARTIFACT }
export const SUPERCODE_LOCAL = channel === "local"
