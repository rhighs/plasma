// A minimal VT screen model for the PTY harness. Ratatui writes only the cells
// that changed, so the raw byte stream cannot answer "what does the terminal
// show now"; this folds the stream into a grid. It implements what the client
// and crossterm emit (cursor moves, erase, insert/delete, scrolling, wrapping)
// and ignores styling, modes and OSC/DCS strings.

export type Screen = {
  /** Feed more raw output. */
  readonly feed: (text: string) => void
  /** The visible rows, right-trimmed. */
  readonly rows: () => string[]
  /** Rows scrolled off the top, oldest first. */
  readonly scrollback: () => string[]
}

export function createScreen(cols: number, rows: number): Screen {
  const blank = () => Array.from({ length: cols }, () => " ")
  let grid = Array.from({ length: rows }, blank)
  const history: string[] = []
  let row = 0
  let col = 0
  let wrap = false
  let top = 0
  let bottom = rows - 1
  let saved = { row: 0, col: 0 }
  let pending = ""

  const text = (line: string[]) => line.join("").replace(/\s+$/, "")
  const clamp = () => {
    row = Math.max(0, Math.min(rows - 1, row))
    col = Math.max(0, Math.min(cols - 1, col))
  }
  const scrollUp = (count: number) => {
    for (let index = 0; index < count; index++) {
      const [gone] = grid.splice(top, 1)
      if (top === 0 && gone) history.push(text(gone))
      grid.splice(bottom, 0, blank())
    }
  }
  const scrollDown = (count: number) => {
    for (let index = 0; index < count; index++) {
      grid.splice(bottom, 1)
      grid.splice(top, 0, blank())
    }
  }
  const lineFeed = () => {
    if (row === bottom) scrollUp(1)
    else row = Math.min(rows - 1, row + 1)
  }
  const put = (char: string) => {
    const width = Bun.stringWidth(char)
    if (width === 0) return
    if (wrap) {
      col = 0
      lineFeed()
      wrap = false
    }
    const line = grid[row]
    if (!line) return
    line[col] = char
    if (width === 2 && col + 1 < cols) line[col + 1] = ""
    if (col + width >= cols) {
      col = cols - 1
      wrap = true
      return
    }
    col += width
  }
  const erase = (line: number, from: number, to: number) => {
    const cells = grid[line]
    if (!cells) return
    for (let index = from; index < to; index++) cells[index] = " "
  }
  const csi = (params: string, final: string) => {
    // Private sequences, such as the kitty keyboard push `CSI > u` and pop
    // `CSI < u`, never move the cursor.
    if (params.startsWith("?") || params.startsWith(">") || params.startsWith("=") || params.startsWith("<")) return
    const values = params.split(";").map((value) => Number.parseInt(value, 10))
    const first = Number.isNaN(values[0] ?? Number.NaN) ? 0 : (values[0] ?? 0)
    const count = Math.max(1, first)
    wrap = false
    switch (final) {
      case "H":
      case "f":
        row = Math.max(1, first) - 1
        col = Math.max(1, Number.isNaN(values[1] ?? Number.NaN) ? 1 : (values[1] ?? 1)) - 1
        return clamp()
      case "A":
        row -= count
        return clamp()
      case "B":
      case "e":
        row += count
        return clamp()
      case "C":
      case "a":
        col += count
        return clamp()
      case "D":
        col -= count
        return clamp()
      case "E":
        row += count
        col = 0
        return clamp()
      case "F":
        row -= count
        col = 0
        return clamp()
      case "G":
      case "`":
        col = count - 1
        return clamp()
      case "d":
        row = count - 1
        return clamp()
      case "K":
        if (first === 0) return erase(row, col, cols)
        if (first === 1) return erase(row, 0, col + 1)
        return erase(row, 0, cols)
      case "J":
        if (first === 0) {
          erase(row, col, cols)
          for (let line = row + 1; line < rows; line++) erase(line, 0, cols)
          return
        }
        if (first === 1) {
          for (let line = 0; line < row; line++) erase(line, 0, cols)
          return erase(row, 0, col + 1)
        }
        grid = Array.from({ length: rows }, blank)
        return
      case "X":
        return erase(row, col, Math.min(cols, col + count))
      case "@": {
        const line = grid[row]
        if (!line) return
        line.splice(col, 0, ...Array.from({ length: count }, () => " "))
        line.length = cols
        return
      }
      case "P": {
        const line = grid[row]
        if (!line) return
        line.splice(col, count)
        while (line.length < cols) line.push(" ")
        return
      }
      case "L":
        if (row < top || row > bottom) return
        for (let index = 0; index < count; index++) {
          grid.splice(bottom, 1)
          grid.splice(row, 0, blank())
        }
        return
      case "M":
        if (row < top || row > bottom) return
        for (let index = 0; index < count; index++) {
          grid.splice(row, 1)
          grid.splice(bottom, 0, blank())
        }
        return
      case "S":
        return scrollUp(count)
      case "T":
        return scrollDown(count)
      case "r":
        top = Math.max(1, first) - 1
        bottom = Math.min(rows, Number.isNaN(values[1] ?? Number.NaN) ? rows : (values[1] ?? rows)) - 1
        row = 0
        col = 0
        return
      case "s":
        saved = { row, col }
        return
      case "u":
        row = saved.row
        col = saved.col
        return
      default:
        return
    }
  }

  const feed = (input: string) => {
    const data = pending + input
    pending = ""
    let index = 0
    while (index < data.length) {
      const char = data[index] ?? ""
      if (char === "\x1b") {
        const next = data[index + 1]
        if (next === undefined) {
          pending = data.slice(index)
          return
        }
        if (next === "[") {
          const match = /^\x1b\[([0-9;?<>=]*)[ -/]*([@-~])/.exec(data.slice(index))
          if (!match) {
            pending = data.slice(index)
            return
          }
          csi(match[1] ?? "", match[2] ?? "")
          index += match[0].length
          continue
        }
        if (next === "]" || next === "P" || next === "_" || next === "^") {
          const rest = data.slice(index + 2)
          const end = /\x07|\x1b\\/.exec(rest)
          if (!end) {
            pending = data.slice(index)
            return
          }
          index += 2 + end.index + end[0].length
          continue
        }
        if (next === "(" || next === ")" || next === "#") {
          index += 3
          continue
        }
        if (next === "7") saved = { row, col }
        if (next === "8") {
          row = saved.row
          col = saved.col
        }
        if (next === "M") {
          if (row === top) scrollDown(1)
          else row = Math.max(0, row - 1)
        }
        if (next === "D") lineFeed()
        if (next === "E") {
          col = 0
          lineFeed()
        }
        index += 2
        continue
      }
      if (char === "\r") {
        col = 0
        wrap = false
      } else if (char === "\n" || char === "\x0b" || char === "\x0c") {
        wrap = false
        lineFeed()
      } else if (char === "\b") {
        col = Math.max(0, col - 1)
        wrap = false
      } else if (char === "\t") {
        col = Math.min(cols - 1, (Math.floor(col / 8) + 1) * 8)
      } else if (char >= " " && char !== "\x7f") {
        const code = data.codePointAt(index) ?? 0
        const glyph = String.fromCodePoint(code)
        put(glyph)
        index += glyph.length
        continue
      }
      index += 1
    }
  }

  return {
    feed,
    rows: () => grid.map(text),
    scrollback: () => [...history],
  }
}
