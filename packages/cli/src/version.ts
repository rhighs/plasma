declare const PLASMA_VERSION: string
declare const PLASMA_CHANNEL: string
declare const PLASMA_ARTIFACT: string

const version = typeof PLASMA_VERSION === "string" ? PLASMA_VERSION : "local"
const channel = typeof PLASMA_CHANNEL === "string" ? PLASMA_CHANNEL : "local"
const artifact = typeof PLASMA_ARTIFACT === "string" ? PLASMA_ARTIFACT : "cli"

export { version as PLASMA_VERSION, channel as PLASMA_CHANNEL, artifact as PLASMA_ARTIFACT }
export const PLASMA_LOCAL = channel === "local"
