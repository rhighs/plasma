import { isInspectUi } from "./inspect"

export type PickerOpts = {
  onHover: (el: Element | null) => void
  onPick: (el: Element) => void
  onExit: () => void
}

const SWALLOWED = [
  "pointerdown",
  "pointerup",
  "mousedown",
  "mouseup",
  "dblclick",
  "auxclick",
  "contextmenu",
  "touchstart",
  "touchend",
]

const TOUCH = ["touchstart", "touchend"]
const KEYS = ["keydown", "keyup", "keypress"]

let activeKey: ((e: KeyboardEvent) => void) | null = null

if (typeof window !== "undefined") {
  KEYS.forEach((t) => window.addEventListener(t, (e) => activeKey?.(e as KeyboardEvent), true))
}

export function startPicker(doc: Document, opts: PickerOpts): () => void {
  const swallow = (e: Event) => {
    if (isInspectUi(e.target instanceof Element ? e.target : null)) return
    if (!TOUCH.includes(e.type)) e.preventDefault()
    e.stopImmediatePropagation()
  }
  const onClick = (e: Event) => {
    const el = e.target instanceof Element ? e.target : null
    if (!el || isInspectUi(el)) return
    e.preventDefault()
    e.stopImmediatePropagation()
    opts.onPick(el)
  }
  const onMove = (e: Event) => {
    const el = e.target instanceof Element ? e.target : null
    opts.onHover(el && !isInspectUi(el) ? el : null)
  }
  const onFocus = (e: Event) => {
    const el = e.target instanceof Element ? e.target : null
    if (el && !isInspectUi(el)) opts.onHover(el)
  }
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault()
      e.stopImmediatePropagation()
      if (e.type === "keydown") opts.onExit()
      return
    }
    const el = e.target instanceof Element ? e.target : null
    if (isInspectUi(el)) return
    if (e.key !== "Enter" && e.key !== " ") return
    e.preventDefault()
    e.stopImmediatePropagation()
    if (e.type !== "keydown" || e.repeat) return
    const cur = doc.activeElement
    if (cur && cur !== doc.body && !isInspectUi(cur)) opts.onPick(cur)
  }
  SWALLOWED.forEach((t) => doc.addEventListener(t, swallow, true))
  doc.addEventListener("click", onClick, true)
  doc.addEventListener("pointermove", onMove, true)
  doc.addEventListener("focusin", onFocus, true)
  activeKey = onKey
  return () => {
    if (activeKey === onKey) activeKey = null
    SWALLOWED.forEach((t) => doc.removeEventListener(t, swallow, true))
    doc.removeEventListener("click", onClick, true)
    doc.removeEventListener("pointermove", onMove, true)
    doc.removeEventListener("focusin", onFocus, true)
  }
}
