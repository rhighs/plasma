#!/usr/bin/env bun
/**
 * Type-level smoke check that the remote contract composes into the shapes the
 * code generator needs. Run alongside the package typecheck.
 */
import { RemoteApi } from "../src/remote/api.js"

const groups = Object.keys(RemoteApi.groups).sort()
if (groups.length !== 7) throw new Error(`expected 7 remote groups, found ${groups.length}: ${groups.join(", ")}`)
console.log(groups.join("\n"))
