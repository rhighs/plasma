const SESSION_CONTENT_MIN_WIDTH = 44

export function clampSessionPaneWidth(width: number, total: number) {
  const half = Math.max(1, Math.floor(total / 2))
  // Preserve the equal split when there is not enough room for both pane minima.
  return Math.max(Math.min(24, half), Math.min(width, Math.max(half, total - SESSION_CONTENT_MIN_WIDTH)))
}

export function sheetGutter(width: number) {
  return width < 44 ? 1 : 2
}

export function sheetHeight(height: number, size: "medium" | "large" | "xlarge" = "medium") {
  if (size === "xlarge") return Math.max(3, height - 2)
  return Math.min(height, Math.max(8, Math.floor(height * 0.6)))
}
