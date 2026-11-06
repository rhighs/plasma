#!/usr/bin/env bun
import fs from "fs/promises"
import path from "path"
import { $ } from "bun"

const root = path.resolve(process.argv[2] ?? ".")

const skip = [
  /^bun\.lock$/,
  /(^|\/)LICENSE[^/]*$/,
  /^packages\/core\/src\/models-dev\/snapshot\.txt$/,
  /^packages\/core\/test\/plugin\/fixtures\/models-dev[^/]*\.json$/,
  /^script\/rename\.ts$/,
]

// Upstream's TypeScript TUI, its packages and every OpenTUI/Solid surface were
// replaced by the Rust client in crates/. The renamed worktree drops them, so a
// merge of it never recreates them.
const dropped = [
  /^packages\/(?:tui|theme|merman|latex)\//,
  /^packages\/plugin\/src\/tui\//,
  /^packages\/simulation\/src\/(?:frontend\/|recording\.ts$)/,
  /^packages\/simulation\/test\/(?:actions|frontend-server|recording)\.test\.ts$/,
  /^packages\/client\/src\/solid\//,
  /^packages\/client\/test\/solid-/,
  /^packages\/cli\/dev\//,
  /^packages\/cli\/src\/ui\/timeline\.tsx$/,
  /^packages\/cli\/test\/vite-/,
  /^script\/upgrade-opentui\.ts$/,
  /^patches\/solid-js@/,
]
export const isDropped = (file: string) => dropped.some((re) => re.test(file))

const keep: { file?: RegExp; re: RegExp }[] = [
  { re: /(?:[\w-]+\.)*opencode\.ai(?:\/[^\s"'`)\]]*)?/g },
  { re: /github\.com\/[\w.-]+\/[\w.-]*opencode[\w./#-]*/g },
  { re: /anomalyco\/opencode[\w./#-]*/g },
  { re: /\b[\w-]+\/opencode#\d+/g },
  { re: /aleks-spv\/opencode_retrypush|yuhp\/opencode-models-discovery|PLOKMCHINA\/opencode-models-sync/g },
  { re: /@opencode-ai\/[\w./-]*/g },
  { re: /(?<![@\w/.-])opencode-ai@[\w.-]*/g },
  { re: /\bopencode-gitlab-auth\b|vite-plugin-opencode/g },
  { re: /\bopencode-pty\b/g },
  { re: /\bOPENCODE_(?:PTY_RUNTIME_DIR|API_KEY|GITLAB_AUTH_CLIENT_ID|GATEWAYS|DRIVE(?:_RENDERER)?)\b/g },
  { re: /\bopencode-drive\b|opencode-ui-snapshot-v1/g },
  { re: /x-opencode-(?:project|session|client)\b|x-opencode-\*/gi },
  { re: /opencode-next\.db|opencode-merge-base|opencode-review\.json/g },
  { re: /\/\.well-known\/opencode\b/g },
  { re: /originator\s*[:=]\s*"opencode"|referrer:\s*"opencode"/g },
  { re: /"X-Cerebras-3rd-Party-Integration":\s*"opencode"|"x-client-name":\s*"opencode2"/gi },
  { re: /GitLab OAuth application for OpenCode/g },
  { re: /\bai\.opencode\//g },
  { re: /"opencode-go", "opencode"/g },
  { re: /\bopencode-go\b|\bopencode-zen[\w-]*|\bOpenCode ?Zen\b|\bOpenCode (?:Go|Console)\b/g },
  { re: /\bProvider\.?ID\.opencode\b|\bProvider\.?ID\.make\("opencode(?:-go)?"\)/g },
  { re: /providerID(?:\s*===\s*|:\s*)"opencode"|\bid: "opencode"|(?:\bvalue: |\[)"opencode"(?=,)/g },
  { re: /"github-copilot", "opencode", "xai"|"opencode", "opencode-go"|\["opencode", 1\]|\bopencode: 1\b/g },
  { re: /opencode: schema\.make\("opencode"\)|disabled_providers: \["opencode"|providerMetadataKey: "opencode"/g },
  { re: /\bp === "opencode"|\bisOpencode\b|\bprovider: "opencode"|opencode: \{ input_tokens|"provider:opencode"/g },
  {
    re: /ref\("opencode",|provider === "opencode"\) return "OpenCode"|webSearchProviderLabel\("opencode"\)\)\.toBe\("Web Search via OpenCode"\)/g,
  },
  { re: /regardless of OpenCode provider|an OpenCode hosted|OpenCode's own gateways|OpenCode includes free models/g },
  { re: /(?:\(dir|"\.git"),\s*"opencode"\)/g },
  {
    re: /\bOpenCode v[12]\b|Anomaly\/OpenCode|compatible with OpenCode|global OpenCode config|mirrors the OpenCode app|\bupstream OpenCode\b|OpenCode gateways/g,
  },
  {
    re: /installed upstream `opencode`|an installed opencode\b|~\/\.config\/opencode\b|`\.opencode\/glossary`|`\.opencode` maintenance agents/g,
  },
  { re: /opencode-legacy/g },
  { file: /\.md$/, re: /packages\/opencode\b/g },
  { re: /marquee\.enter\("first", "opencode"/g },
  {
    file: /^packages\/ai\/test\//,
    re: /Hello from OpenCode[.!]?|\\"(?:OpenCode\.?|opencode)\\"|"from", "(?:OpenCode\.?|opencode)"|opencode-image-test/g,
  },
  { file: /^packages\/ai\/test\/provider\/evaluation\.recorded\.test\.ts$/, re: /"opencode"/g },
  { file: /^packages\/ai\/test\/provider\/transcription-recording\.ts$/, re: /"OpenCode" versus "Open Code"/g },
  { file: /^packages\/core\/test\/config\/provider\.test\.ts$/, re: /^\s+opencode: \{/gm },
  {
    file: /^packages\/core\/test\/session-model-request-hooks\.test\.ts$/,
    re: /OpenCode (?:correlation headers|gateways)|"x-opencode-"|headers\("opencode"\)/g,
  },
  { file: /^docs\/issues\.md$/, re: /^\| \[#\d+\]\([^)]*\)[^|]*/gm },
]

const substitute = (text: string) =>
  text
    .replaceAll("@opencode/", "@plasma/")
    .replaceAll("OPENCODE", "PLASMA")
    .replaceAll("OpenCode", "Plasma")
    .replaceAll("Opencode", "Plasma")
    .replaceAll("openCode", "plasma")
    .replaceAll("opencode", "plasma")
    .replace(/\b([Aa])n (`?)(plasma|Plasma|PLASMA)\b/g, "$1 $2$3")

export const rename = (file: string, text: string) => {
  const held: string[] = []
  const guarded = keep
    .filter((rule) => !rule.file || rule.file.test(file))
    .reduce((acc, rule) => acc.replace(rule.re, (match) => `${held.push(match) - 1}`), text)
  return restore(substitute(guarded), held)
}

const restore = (text: string, held: string[]): string =>
  text.includes("")
    ? restore(
        text.replace(/(\d+)/g, (_, i) => held[Number(i)]),
        held,
      )
    : text

if (import.meta.main) {
  const listed = (await $`git ls-files -z`.cwd(root).text()).split("\0").filter(Boolean)
  const drops = listed.filter(isDropped)
  for (let i = 0; i < drops.length; i += 500) await $`git rm -q -- ${drops.slice(i, i + 500)}`.cwd(root)
  const files = listed.filter((file) => !isDropped(file))
  const edited = await Promise.all(
    files
      .filter((file) => !skip.some((re) => re.test(file)))
      .map(async (file) => {
        const target = path.join(root, file)
        const stat = await fs.lstat(target).catch(() => undefined)
        if (!stat?.isFile()) return false
        const buf = await fs.readFile(target)
        if (buf.subarray(0, 8000).includes(0)) return false
        const text = buf.toString("utf8")
        const next = rename(file, text)
        if (next === text) return false
        await fs.writeFile(target, next)
        return true
      }),
  )
  const moves = files.map((file) => [file, rename(file, file)] as const).filter(([src, dst]) => src !== dst)
  for (const [src, dst] of moves) {
    await fs.mkdir(path.dirname(path.join(root, dst)), { recursive: true })
    await $`git mv ${src} ${dst}`.cwd(root).quiet()
  }
  console.log(`dropped ${drops.length} files; edited ${edited.filter(Boolean).length} files, moved ${moves.length}`)
}
