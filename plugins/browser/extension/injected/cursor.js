// Visible agent cursor overlay, injected into a page via CDP Runtime.evaluate.
// Idempotent: re-running it only returns true when the overlay already exists.
;(() => {
  const KEY = "__supercodeCursor"
  if (window[KEY]) return true

  const host = document.createElement("div")
  host.setAttribute("data-supercode-cursor", "")
  host.style.cssText = "position:fixed;left:0;top:0;width:0;height:0;z-index:2147483647;pointer-events:none"
  const root = host.attachShadow({ mode: "open" })

  const style = document.createElement("style")
  style.textContent = [
    ".cursor{position:fixed;left:0;top:0;width:24px;height:24px;transform:translate(-80px,-80px);",
    "transition:transform 420ms cubic-bezier(.22,.9,.28,1);",
    "filter:drop-shadow(0 1px 3px rgba(0,0,0,.5))}",
    ".ripple{position:fixed;width:22px;height:22px;margin:-11px 0 0 -11px;border-radius:50%;",
    "border:2px solid #2f6feb;opacity:0;pointer-events:none}",
    ".ripple.on{animation:scb-ripple 540ms ease-out}",
    "@keyframes scb-ripple{0%{opacity:.95;transform:scale(.35)}100%{opacity:0;transform:scale(2.8)}}",
    ".tag{position:fixed;left:0;top:0;transform:translate(16px,22px);background:#2f6feb;color:#fff;",
    "font:11px/1.3 -apple-system,system-ui,sans-serif;padding:2px 6px;border-radius:6px;opacity:.92;",
    "white-space:nowrap;max-width:220px;overflow:hidden;text-overflow:ellipsis}",
  ].join("")

  const cursor = document.createElement("div")
  cursor.className = "cursor"
  cursor.innerHTML =
    '<svg width="24" height="24" viewBox="0 0 24 24"><path d="M5 2.5 5 20.6 9.9 16 13.2 22.6 16.1 21.2 12.9 14.8 19.6 14.6Z" fill="#111" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>'
  const ripple = document.createElement("div")
  ripple.className = "ripple"
  const tag = document.createElement("div")
  tag.className = "tag"
  tag.style.opacity = "0"

  root.append(style, cursor, ripple, tag)
  document.documentElement.appendChild(host)

  window[KEY] = {
    move(x, y, label) {
      cursor.style.transform = `translate(${x - 4}px, ${y - 3}px)`
      if (typeof label === "string" && label.length > 0) {
        tag.textContent = label
        tag.style.left = `${x}px`
        tag.style.top = `${y}px`
        tag.style.opacity = "0.92"
      } else {
        tag.style.opacity = "0"
      }
    },
    ripple(x, y) {
      ripple.style.left = `${x}px`
      ripple.style.top = `${y}px`
      ripple.classList.remove("on")
      void ripple.offsetWidth
      ripple.classList.add("on")
    },
  }
  return true
})()
