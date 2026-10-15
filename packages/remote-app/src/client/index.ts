/**
 * The composition root's client wiring: the provider that owns the connection,
 * the credentials and the lifecycle, and the hooks a route uses to read them.
 */
export { ClientProvider } from "./provider.js"
export { controlPlaneURL } from "./config.js"
export { useRemote } from "@supercode/remote-ui/remote"
export type { Remote, RemoteAccountState } from "@supercode/remote-ui/remote"
