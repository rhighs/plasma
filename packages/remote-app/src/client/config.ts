import { nativeControlPlaneOrigin } from "./origin.js"

/**
 * Native builds take this from the build environment. There is deliberately no
 * loopback fallback: this module is the path which can attach SecureStore
 * bearer credentials.
 */
export const controlPlaneURL = nativeControlPlaneOrigin((process.env.EXPO_PUBLIC_CONTROL_URL ?? "").trim())
