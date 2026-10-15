/**
 * Where the control plane is.
 *
 * `EXPO_PUBLIC_CONTROL_URL` is inlined into the bundle at build time, which is
 * how one web export and one mobile build can point at different deployments
 * without shipping a second config file. The default is the control plane's
 * own default bind, so a developer runs the service and the app with no setup.
 */
const fallback = "http://127.0.0.1:3000"

export const controlPlaneURL = (process.env.EXPO_PUBLIC_CONTROL_URL ?? "").trim() || fallback
