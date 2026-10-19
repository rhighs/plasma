const { AndroidConfig, withAndroidManifest, withInfoPlist } = require("expo/config-plugins")

const invalidOrigin = "EXPO_PUBLIC_CONTROL_URL must be a credential-free HTTPS origin for a native release"
const loopbackOrigin = "EXPO_PUBLIC_CONTROL_URL must not use an IPv4 or IPv6 loopback origin for a native release"

function releaseOrigin(value) {
  let url
  try {
    url = new URL(value)
  } catch {
    throw new Error(invalidOrigin)
  }
  if (url.protocol !== "https:" || url.username || url.password || url.search || url.hash || url.pathname !== "/")
    throw new Error(invalidOrigin)
  if (isLoopback(url.hostname)) throw new Error(loopbackOrigin)
  return url.origin
}

function requireReleaseOrigin() {
  const value = (process.env.EXPO_PUBLIC_CONTROL_URL ?? "").trim()
  if (!value) throw new Error("EXPO_PUBLIC_CONTROL_URL is required for a native release")
  return releaseOrigin(value)
}

function isLoopback(value) {
  const host = value
    .toLowerCase()
    .replace(/^\[|\]$/g, "")
    .replace(/\.+$/, "")
  if (host === "localhost" || host === "::1" || /^127(?:\.\d{1,3}){3}$/.test(host)) return true
  if (!host.startsWith("::ffff:")) return false

  const mapped = host.slice("::ffff:".length)
  if (/^127(?:\.\d{1,3}){3}$/.test(mapped)) return true
  const parts = mapped.split(":")
  if (parts.length !== 2 || !parts.every((part) => /^[0-9a-f]{1,4}$/.test(part))) return false
  const first = Number.parseInt(parts[0], 16)
  return first >= 0x7f00 && first <= 0x7fff
}

module.exports = function withReleaseOrigin(config) {
  const android = withAndroidManifest(config, (cfg) => {
    requireReleaseOrigin()
    const application = AndroidConfig.Manifest.getMainApplicationOrThrow(cfg.modResults)
    application.$["android:usesCleartextTraffic"] = "false"
    return cfg
  })
  return withInfoPlist(android, (cfg) => {
    requireReleaseOrigin()
    cfg.modResults.NSAppTransportSecurity = { NSAllowsArbitraryLoads: false }
    return cfg
  })
}
module.exports.releaseOrigin = releaseOrigin
module.exports.requireReleaseOrigin = requireReleaseOrigin
