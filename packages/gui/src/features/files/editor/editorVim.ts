import { Facet, Prec, type Extension } from "@codemirror/state"
import { EditorView } from "@codemirror/view"
import { getCM, Vim, vim } from "@replit/codemirror-vim"
import type { CursorStyle } from "../../settings/model/settings"

const writeHandler = Facet.define<() => void, (() => void) | null>({
  combine: (vals) => vals[0] ?? null,
})

let exDefined = false

function defineEx() {
  if (exDefined) return
  exDefined = true
  Vim.defineEx("write", "w", (cm) => cm.cm6.state.facet(writeHandler)?.())
}

export function editorVim(write: () => void): Extension {
  defineEx()
  return [Prec.highest(vim({ status: true })), writeHandler.of(write)]
}

export function vimCommandMode(view: EditorView): boolean {
  const state = getCM(view)?.state.vim
  return !!state && !state.insertMode
}

const fat = ".cm-cursorLayer .cm-fat-cursor"
const ink = "color-mix(in srgb, var(--color-content) 75%, transparent)"

const cursorColors = EditorView.theme({
  [fat]: { background: ink, color: "var(--color-background-base)" },
  [`&:not(.cm-focused) ${fat}`]: {
    background: "none",
    outline: "solid 1px var(--color-content)",
    color: "transparent !important",
  },
})

const shapes: Record<Exclude<CursorStyle, "auto">, Extension> = {
  block: EditorView.theme({
    ".cm-cursor": {
      borderLeft: "none",
      marginLeft: "0",
      width: "1ch",
      background: "color-mix(in srgb, var(--color-content) 55%, transparent)",
    },
  }),
  bar: EditorView.theme({
    [fat]: { width: "2px", overflow: "hidden", color: "transparent !important" },
  }),
  underline: EditorView.theme({
    ".cm-cursor": {
      borderLeft: "none",
      marginLeft: "0",
      boxSizing: "border-box",
      width: "1ch",
      borderBottom: "2px solid var(--color-content)",
    },
    [fat]: {
      background: "none",
      boxSizing: "border-box",
      borderBottom: "2px solid var(--color-content)",
      color: "inherit",
    },
  }),
}

export function editorCursor(style: CursorStyle): Extension {
  return Prec.highest([cursorColors, style === "auto" ? [] : shapes[style]])
}
