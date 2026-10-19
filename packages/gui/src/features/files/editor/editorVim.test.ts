// @vitest-environment happy-dom
import { history, historyKeymap, undo } from "@codemirror/commands"
import { Compartment, EditorState, type Extension } from "@codemirror/state"
import { EditorView, keymap } from "@codemirror/view"
import { getCM, Vim } from "@replit/codemirror-vim"
import { afterEach, describe, expect, it, vi } from "vitest"
import {
  CURSOR_STYLE_DEFAULT,
  loadCursorStyle,
  loadVimMode,
  saveCursorStyle,
  saveVimMode,
  subscribeEditorInput,
} from "../../settings/model/settings"
import { editorCursor, editorVim } from "./editorVim"

const views: EditorView[] = []

afterEach(() => {
  views.splice(0).forEach((view) => view.destroy())
  document.body.replaceChildren()
  localStorage.clear()
})

function mount(doc: string, extensions: Extension[]) {
  const view = new EditorView({
    doc,
    parent: document.body,
    extensions: [...extensions, history(), keymap.of(historyKeymap)],
  })
  views.push(view)
  view.focus()
  return view
}

function press(view: EditorView, key: string, opts: KeyboardEventInit = {}) {
  view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...opts }))
}

function type(view: EditorView, keys: string) {
  keys.split("").forEach((key) => press(view, key))
}

const mode = (view: EditorView) => {
  const vim = getCM(view)?.state.vim
  if (vim?.insertMode) return "insert"
  if (vim?.visualMode) return "visual"
  return "normal"
}

describe("vim editing", () => {
  it("starts in normal mode and leaves it only on insert keys", () => {
    const view = mount("hello world", [editorVim(() => {})])
    expect(mode(view)).toBe("normal")
    type(view, "i")
    expect(mode(view)).toBe("insert")
    press(view, "Escape")
    expect(mode(view)).toBe("normal")
  })

  it("does not edit the document from unmapped normal-mode letters", () => {
    const view = mount("abc", [editorVim(() => {})])
    type(view, "zq")
    expect(view.state.doc.toString()).toBe("abc")
  })

  it("applies motions and operators, then undoes them", () => {
    const view = mount("one\ntwo\nthree", [editorVim(() => {})])
    type(view, "Gdd")
    expect(view.state.doc.toString()).toBe("one\ntwo")
    type(view, "u")
    expect(view.state.doc.toString()).toBe("one\ntwo\nthree")
  })

  it("redoes with ctrl-r", () => {
    const view = mount("one\ntwo", [editorVim(() => {})])
    type(view, "dd")
    type(view, "u")
    press(view, "r", { ctrlKey: true })
    expect(view.state.doc.toString()).toBe("two")
  })

  it("searches forward and jumps to the match", () => {
    const view = mount("alpha\nbeta\ngamma", [editorVim(() => {})])
    Vim.handleEx(getCM(view)!, "/gamma")
    expect(view.state.selection.main.head).toBe(view.state.doc.toString().indexOf("gamma"))
  })

  it("routes :w to the save handler of the targeted editor only", () => {
    const first = vi.fn()
    const second = vi.fn()
    const a = mount("a", [editorVim(first)])
    mount("b", [editorVim(second)])
    Vim.handleEx(getCM(a)!, "w")
    expect(first).toHaveBeenCalledTimes(1)
    expect(second).not.toHaveBeenCalled()
  })

  it("accepts :write as well", () => {
    const write = vi.fn()
    const view = mount("a", [editorVim(write)])
    Vim.handleEx(getCM(view)!, "write")
    expect(write).toHaveBeenCalledTimes(1)
  })

  it("leaves a read-only document untouched", () => {
    const view = mount("keep", [editorVim(() => {}), EditorState.readOnly.of(true)])
    type(view, "x")
    type(view, "ix")
    press(view, "Escape")
    expect(view.state.doc.toString()).toBe("keep")
  })

  it("does not claim keys when vim is not installed", () => {
    const view = mount("abc", [])
    const ev = new KeyboardEvent("keydown", { key: "i", bubbles: true, cancelable: true })
    view.contentDOM.dispatchEvent(ev)
    expect(getCM(view)).toBeNull()
    expect(ev.defaultPrevented).toBe(false)
  })

  it("can be toggled at runtime through a compartment and keeps the document", () => {
    const slot = new Compartment()
    const view = mount("abc", [slot.of([])])
    expect(getCM(view)).toBeNull()
    view.dispatch({ effects: slot.reconfigure(editorVim(() => {})) })
    expect(mode(view)).toBe("normal")
    expect(view.state.doc.toString()).toBe("abc")
    undo(view)
  })
})

describe("cursor style", () => {
  const css = () => [...document.querySelectorAll("style")].map((el) => el.textContent).join("\n")

  it("emits block rules for block", () => {
    mount("a", [editorCursor("block")])
    expect(css()).toContain("width: 1ch")
  })

  it("emits underline rules for both the native and vim cursors", () => {
    mount("a", [editorCursor("underline"), editorVim(() => {})])
    const text = css()
    expect(text).toContain(".cm-cursor")
    expect(text).toContain(".cm-fat-cursor")
    expect(text).toContain("border-bottom: 2px solid var(--color-content)")
  })

  it("switches between insert and normal under auto", () => {
    const view = mount("abc", [editorVim(() => {}), editorCursor("auto")])
    expect(mode(view)).toBe("normal")
    type(view, "i")
    expect(mode(view)).toBe("insert")
  })
})

describe("persisted editor input settings", () => {
  it("defaults to vim off and auto cursor", () => {
    expect(loadVimMode()).toBe(false)
    expect(loadCursorStyle()).toBe(CURSOR_STYLE_DEFAULT)
  })

  it("persists both and notifies subscribers", () => {
    const onChange = vi.fn()
    const stop = subscribeEditorInput(onChange)
    saveVimMode(true)
    saveCursorStyle("underline")
    expect(loadVimMode()).toBe(true)
    expect(loadCursorStyle()).toBe("underline")
    expect(onChange).toHaveBeenCalledTimes(2)
    stop()
    saveVimMode(false)
    expect(onChange).toHaveBeenCalledTimes(2)
  })

  it("falls back to auto for an unknown stored cursor", () => {
    localStorage.setItem("supercode.editor-cursor", "triangle")
    expect(loadCursorStyle()).toBe("auto")
  })
})
