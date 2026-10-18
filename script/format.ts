#!/usr/bin/env bun

import { $ } from "bun"

await $`biome format --write .`
