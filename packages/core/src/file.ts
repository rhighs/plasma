export * as File from "./file.js"

import { FileDiff } from "@plasma/schema/file-diff"

export const Diff = FileDiff.Info
export type Diff = typeof Diff.Type
