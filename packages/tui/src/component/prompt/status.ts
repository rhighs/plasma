import { Locale } from "../../util/locale"
import { stringWidth } from "../../util/string-width"
import { truncateFilePath } from "../../ui/file-path"

export type PromptStatusLine = { model?: string; location?: string; ctx?: string }

const SEP = " · "

export function promptStatusText(line: PromptStatusLine) {
  return [line.model, line.location, line.ctx].filter(Boolean).join(SEP)
}

function fits(line: PromptStatusLine, width: number) {
  return stringWidth(promptStatusText(line)) <= width
}

function location(directory: string, branch: string | undefined, room: number) {
  const branchRoom = room - stringWidth(directory) - 3
  if (branch && branchRoom >= 6) return `${directory} (${Locale.truncateWidth(branch, branchRoom)})`
  if (stringWidth(directory) <= room) return directory
  if (room >= 12) return truncateFilePath(directory, room)
}

export function promptStatusLine(input: {
  width: number
  model?: string
  directory?: string
  branch?: string
  ctx?: string
}): PromptStatusLine {
  const all = {
    model: input.model,
    location: input.directory ? `${input.directory}${input.branch ? ` (${input.branch})` : ""}` : undefined,
    ctx: input.ctx,
  }
  if (fits(all, input.width)) return all
  const place = (model: string | undefined) => {
    if (!input.directory) return
    const rest = promptStatusText({ model, ctx: input.ctx })
    const room = input.width - stringWidth(rest) - (rest ? SEP.length : 0)
    const loc = location(input.directory, input.branch, room)
    if (loc) return { model, location: loc, ctx: input.ctx }
  }
  const placed = place(input.model) ?? place(undefined)
  if (placed) return placed
  const bare = { model: input.model, ctx: input.ctx }
  if (fits(bare, input.width)) return bare
  if (input.ctx && fits({ ctx: input.ctx }, input.width)) return { ctx: input.ctx }
  return {}
}
