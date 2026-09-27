import type { TreeSitterClient } from "@opentui/core"

// Tree-sitter reparses the whole document on every request in one shared worker. Streaming code
// stays hidden until its first highlight arrives, so a request the worker never answers used to
// hide text indefinitely. Oversized or slow requests now resolve without highlights (plain text).
export const HIGHLIGHT_MAX_LENGTH = 64 * 1024
export const HIGHLIGHT_TIMEOUT = 2_000

const bounded = new WeakSet<TreeSitterClient>()

export function boundHighlighting(
  client: TreeSitterClient,
  limits = { maxLength: HIGHLIGHT_MAX_LENGTH, timeout: HIGHLIGHT_TIMEOUT },
) {
  if (bounded.has(client)) return
  bounded.add(client)
  const highlightOnce = client.highlightOnce.bind(client)
  // Timed-out requests still queued in the worker. New requests skip the worker until it catches
  // up, so a stalled worker cannot build a backlog.
  let stalled = 0
  client.highlightOnce = (content, filetype) => {
    if (content.length > limits.maxLength || stalled > 0) return Promise.resolve({ highlights: [] })
    const request = highlightOnce(content, filetype)
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        stalled++
        const settle = () => stalled--
        request.then(settle, settle)
        resolve({ highlights: [], warning: `Highlighting ${filetype} timed out` })
      }, limits.timeout)
      request.then(
        (result) => {
          clearTimeout(timer)
          resolve(result)
        },
        (error) => {
          clearTimeout(timer)
          reject(error)
        },
      )
    })
  }
}
