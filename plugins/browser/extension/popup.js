const el = (id) => document.getElementById(id)

function render(status) {
  const lines = []
  lines.push(status.connected ? "Bridge: connected" : "Bridge: not connected")
  lines.push(`Paired: ${status.paired ? "yes" : "no"}`)
  lines.push(`Port: ${status.bridgePort}`)
  if (status.error) lines.push(`Error: ${status.error}`)
  el("status").textContent = lines.join("\n")
}

async function refresh() {
  try {
    const status = await chrome.runtime.sendMessage({ type: "status" })
    if (status) render(status)
  } catch {
    el("status").textContent = "Background worker unavailable; try reopening the popup."
  }
}

el("pair").addEventListener("click", async () => {
  el("pair").disabled = true
  try {
    const response = await chrome.runtime.sendMessage({ type: "pair", code: el("code").value })
    if (response && response.ok === false) el("status").textContent = `Pairing failed: ${response.error}`
  } finally {
    el("pair").disabled = false
    setTimeout(refresh, 400)
  }
})

el("reconnect").addEventListener("click", async () => {
  await chrome.runtime.sendMessage({ type: "reconnect" })
  setTimeout(refresh, 400)
})

el("forget").addEventListener("click", async () => {
  await chrome.runtime.sendMessage({ type: "forget" })
  setTimeout(refresh, 400)
})

refresh()
setInterval(refresh, 1000)
