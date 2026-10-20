// @vitest-environment happy-dom
import { EditorView } from "@codemirror/view"
import { afterEach, describe, expect, it } from "vitest"
import { editorSymbols, type SymbolHandlers } from "./editorSymbols"

const views: EditorView[] = []

afterEach(() => {
  views.splice(0).forEach((view) => view.destroy())
  document.body.replaceChildren()
})

function mount(doc: string) {
  const calls: string[] = []
  const handlers: SymbolHandlers = {
    request: (op, _view, pos) => void calls.push(`${op}@${pos}`),
    history: (dir) => {
      calls.push(dir)
      return true
    },
    menu: (_view, pos, at) => void calls.push(`menu@${pos}:${at.x},${at.y}`),
  }
  const view = new EditorView({ doc, parent: document.body, extensions: [editorSymbols(handlers)] })
  views.push(view)
  view.dispatch({ selection: { anchor: 4 } })
  return { view, calls }
}

function press(view: EditorView, key: string, opts: KeyboardEventInit = {}) {
  view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...opts }))
}

describe("editorSymbols", () => {
  it("maps F12, Shift-F12 and Alt-arrows to definition, references and history", () => {
    const { view, calls } = mount("const foo = 1\nfoo\n")
    press(view, "F12")
    press(view, "F12", { shiftKey: true })
    press(view, "ArrowLeft", { altKey: true })
    press(view, "ArrowRight", { altKey: true })
    expect(calls).toEqual(["definition@4", "references@4", "back", "forward"])
  })

  it("requests a definition on Ctrl/Cmd-click and ignores a plain click", () => {
    const { view, calls } = mount("const foo = 1\nfoo\n")
    view.posAtCoords = () => 14
    const click = (opts: MouseEventInit) =>
      view.contentDOM.dispatchEvent(
        new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, ...opts }),
      )
    click({})
    click({ ctrlKey: true })
    click({ metaKey: true })
    expect(calls).toEqual(["definition@14", "definition@14"])
  })

  it("opens the symbol menu at the pointer on context menu", () => {
    const { view, calls } = mount("const foo = 1\nfoo\n")
    view.posAtCoords = () => 7
    view.contentDOM.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 30, clientY: 40 }),
    )
    expect(calls).toEqual(["menu@7:30,40"])
  })
})
