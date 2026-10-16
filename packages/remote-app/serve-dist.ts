#!/usr/bin/env bun
/**
 * Serves the exported web build.
 *
 * A static file server is not enough for this app: every route below `/` is
 * client-side, so an unknown path is a deep link rather than a 404 and has to
 * fall back to index.html.
 */
const root = new URL("./dist/", import.meta.url).pathname
const port = Number(process.env.PORT ?? 8080)

Bun.serve({
  port,
  hostname: "127.0.0.1",
  async fetch(request) {
    const path = decodeURIComponent(new URL(request.url).pathname).replace(/^\//, "")
    const file = Bun.file(root + path)
    if (path !== "" && (await file.exists())) return new Response(file)
    return new Response(Bun.file(root + "index.html"), { headers: { "content-type": "text/html" } })
  },
})
console.log(`serving ${root} on http://127.0.0.1:${port}`)
