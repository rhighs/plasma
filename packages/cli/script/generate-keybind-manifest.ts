#!/usr/bin/env bun

import path from "node:path"
import { manifest } from "../src/config/keybind"

// The Rust client and the cheatsheet check read the committed manifest, so a
// definition change must regenerate it in the same commit.
const file = path.join(import.meta.dirname, "..", "src", "config", "keybind-manifest.json")
const text = JSON.stringify(manifest(), null, 2) + "\n"

if (process.argv.includes("--check")) {
  const current = await Bun.file(file)
    .text()
    .catch(() => "")
  if (current !== text) {
    console.error(`keybind manifest is stale: ${file}\nRun: bun run --cwd packages/cli generate:keybind-manifest`)
    process.exit(1)
  }
  process.exit(0)
}

await Bun.write(file, text)
console.log(file)
