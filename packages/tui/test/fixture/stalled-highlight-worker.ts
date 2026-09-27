// A tree-sitter worker that initializes but never answers a highlight request.
self.onmessage = (event: MessageEvent<{ type: string }>) => {
  if (event.data.type === "INIT") self.postMessage({ type: "INIT_RESPONSE" })
}
