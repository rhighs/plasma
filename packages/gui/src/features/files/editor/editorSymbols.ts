import { Prec, type Extension } from "@codemirror/state"
import { EditorView, keymap } from "@codemirror/view"
import type { SymbolOp } from "../model/symbolNav"

export type SymbolHandlers = {
  request: (op: SymbolOp, view: EditorView, pos: number) => void
  history: (dir: "back" | "forward") => boolean
  menu: (view: EditorView, pos: number, at: { x: number; y: number }) => void
}

export function editorSymbols(h: SymbolHandlers): Extension {
  return [
    Prec.high(
      keymap.of([
        {
          key: "F12",
          run: (view) => {
            h.request("definition", view, view.state.selection.main.head)
            return true
          },
        },
        {
          key: "Shift-F12",
          run: (view) => {
            h.request("references", view, view.state.selection.main.head)
            return true
          },
        },
        { key: "Alt-ArrowLeft", run: () => h.history("back") },
        { key: "Alt-ArrowRight", run: () => h.history("forward") },
      ]),
    ),
    EditorView.domEventHandlers({
      mousedown: (event, view) => {
        if (event.button !== 0 || !(event.metaKey || event.ctrlKey)) return false
        const pos = view.posAtCoords({ x: event.clientX, y: event.clientY })
        if (pos === null) return false
        event.preventDefault()
        h.request("definition", view, pos)
        return true
      },
      contextmenu: (event, view) => {
        const pos = view.posAtCoords({ x: event.clientX, y: event.clientY })
        if (pos === null) return false
        event.preventDefault()
        h.menu(view, pos, { x: event.clientX, y: event.clientY })
        return true
      },
    }),
  ]
}
