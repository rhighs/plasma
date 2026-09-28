import { mark, markRow, wordmark } from "../logo"

const reset = "\x1b[0m"
const bold = "\x1b[1m"
const dim = "\x1b[90m"
const accent = "\x1b[38;2;61;90;254m"

function banner(pad = "") {
  return wordmark.map(
    (line, idx) => `${pad}${idx === markRow ? `${accent}${mark}${reset}  ` : "   "}${bold}${line}${reset}`,
  )
}

export function sessionEpilogue(input: { title: string; sessionID?: string }) {
  const weak = (text: string) => `${dim}${text.padEnd(10, " ")}${reset}`
  return [
    ...banner("  "),
    "",
    `  ${weak("session")}${bold}${input.title}${reset}`,
    `  ${weak("continue")}${bold}supercode -s ${input.sessionID}${reset}`,
    "",
  ].join("\n")
}
