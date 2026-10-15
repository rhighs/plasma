/**
 * The shared, platform-neutral foundation for the web and mobile remote
 * clients: a typed transport over the control-plane HTTP API, the live client
 * socket with its reconnect semantics, a lifecycle seam the app implements per
 * platform, and the replay anchors every reconnect resumes from.
 *
 * Nothing here imports a platform API. `@supercode/remote-client` may depend on
 * `@supercode/protocol` and `@supercode/schema`; it must never reach
 * `@supercode/core` or `@supercode/server`, and a bundling test enforces both.
 */
export * as AnchorStore from "./anchor-store.js"
export * as Connection from "./connection.js"
export * as Http from "./http.js"
export * as Lifecycle from "./lifecycle.js"
