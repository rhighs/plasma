import { nativeControlPlaneOrigin } from "./origin.js"

/** Read from the build environment. No loopback fallback: this module can attach SecureStore bearer credentials. */
export const controlPlaneURL = nativeControlPlaneOrigin((process.env.EXPO_PUBLIC_CONTROL_URL ?? "").trim())
