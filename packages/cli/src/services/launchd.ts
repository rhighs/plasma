import { execFileSync } from "node:child_process"
import { mkdirSync, rmSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"
import path from "node:path"

export function label(channel: string) {
  return `dev.supercode.service.${channel.replace(/[^a-zA-Z0-9._-]/g, "-")}`
}

export function plistPath(channel: string) {
  return path.join(homedir(), "Library", "LaunchAgents", `${label(channel)}.plist`)
}

export function plist(input: {
  channel: string
  command: readonly string[]
  log: string
  env: Readonly<Record<string, string>>
}) {
  const str = (x: string) => `<string>${x.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")}</string>`
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>${str(label(input.channel))}
  <key>ProgramArguments</key>
  <array>${input.command.map(str).join("")}</array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key>
  <dict><key>SuccessfulExit</key><false/></dict>
  <key>StandardOutPath</key>${str(input.log)}
  <key>StandardErrorPath</key>${str(input.log)}
  <key>EnvironmentVariables</key>
  <dict>${Object.entries(input.env)
    .map(([k, v]) => `<key>${k}</key>${str(v)}`)
    .join("")}</dict>
</dict>
</plist>
`
}

export function install(input: { channel: string; command: readonly string[]; log: string }) {
  if (process.platform !== "darwin") throw new Error("service install is only supported on macOS")
  const file = plistPath(input.channel)
  const env = Object.fromEntries(
    (["PATH", "HOME", "SHELL", "LANG"] as const).flatMap((k) => (process.env[k] ? [[k, process.env[k]]] : [])),
  )
  mkdirSync(path.dirname(file), { recursive: true })
  mkdirSync(path.dirname(input.log), { recursive: true })
  writeFileSync(file, plist({ ...input, env }))
  bootout(input.channel)
  execFileSync("launchctl", ["bootstrap", domain(), file])
  return file
}

export function uninstall(channel: string) {
  if (process.platform !== "darwin") throw new Error("service uninstall is only supported on macOS")
  bootout(channel)
  rmSync(plistPath(channel), { force: true })
}

function domain() {
  return `gui/${process.getuid?.() ?? 0}`
}

function bootout(channel: string) {
  try {
    execFileSync("launchctl", ["bootout", `${domain()}/${label(channel)}`], { stdio: "ignore" })
  } catch {}
}

export * as Launchd from "./launchd"
