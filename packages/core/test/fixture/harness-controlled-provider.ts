import fs from "node:fs"
import { spawn } from "node:child_process"

const [readyFile, descendantFile, environmentFile] = process.argv.slice(2)

if (!readyFile || !descendantFile || !environmentFile) {
  throw new Error("Expected controlled harness fixture paths.")
}

let buffer = ""
let started = false

process.stdin.setEncoding("utf8")
process.stdin.on("data", (chunk) => {
  buffer += chunk
  const lines = buffer.split("\n")
  buffer = lines.pop() ?? ""
  for (const line of lines) {
    if (started || !line.trim()) continue
    const input = JSON.parse(line) as { readonly type?: unknown }
    if (input.type !== "user") continue
    started = true
    const descendant = spawn(process.execPath, ["-e", "setInterval(() => {}, 60_000)"], { stdio: "ignore" })
    fs.writeFileSync(descendantFile, String(descendant.pid))
    fs.writeFileSync(
      environmentFile,
      JSON.stringify({
        configured: process.env.HARNESS_CONTROLLED_SETTING,
        inherited: process.env.SUPERCODE_HARNESS_INTEGRATION_SECRET,
      }),
    )
    process.stdout.write('{"type":"system","subtype":"init","session_id":"sess_controlled"}\n')
    process.stdout.write(
      '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"controlled output"}}}\n',
    )
    fs.writeFileSync(readyFile, "ready")
  }
})
