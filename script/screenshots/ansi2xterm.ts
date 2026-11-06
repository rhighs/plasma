const [src, dst, title = "plasma", colsArg, rowsArg] = process.argv.slice(2)
const cols = Number(colsArg ?? 120)
const rows = Number(rowsArg ?? 36)
const text = (await Bun.file(src).text()).replace(/\n$/, "").replace(/\n/g, "\r\n")
const tally = new Map<string, number>()
for (const m of text.matchAll(/\x1b\[48;2;(\d+);(\d+);(\d+)m([^\x1b]*)/g)) {
  const k = `rgb(${m[1]},${m[2]},${m[3]})`
  tally.set(k, (tally.get(k) ?? 0) + m[4]!.length)
}
const bg = [...tally.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? "#000000"
await Bun.write(
  dst,
  `<!doctype html><html><head><meta charset="utf-8"><title>${title}</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/@xterm/xterm@5.5.0/css/xterm.min.css">
<script src="https://cdn.jsdelivr.net/npm/@xterm/xterm@5.5.0/lib/xterm.min.js"></script>
<script src="https://cdn.jsdelivr.net/npm/@xterm/addon-canvas@0.7.0/lib/addon-canvas.min.js"></script>
<style>html,body{margin:0;background:${bg}}#t{padding:18px 20px;display:inline-block}</style></head>
<body><div id="t"></div><script>
const term = new Terminal({ cols: ${cols}, rows: ${rows}, fontFamily: "Menlo, monospace", fontSize: 14, lineHeight: 1.0, customGlyphs: true, allowTransparency: false, theme: { background: ${JSON.stringify(bg)}, foreground: "#BEC7D1" }, cursorInactiveStyle: "none" })
term.open(document.getElementById("t"))
term.loadAddon(new CanvasAddon.CanvasAddon())
term.write(${JSON.stringify(text)} + "\\x1b[?25l")
</script></body></html>`,
)
