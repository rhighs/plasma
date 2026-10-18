/**
 * The browser retains an explicit loopback default for local development.
 * Native builds use `config.ts`, which has no fallback and validates the
 * control-plane origin before the bearer-capable provider starts.
 */
const fallback = "http://127.0.0.1:3000"

export const controlPlaneURL = (process.env.EXPO_PUBLIC_CONTROL_URL ?? "").trim() || fallback
