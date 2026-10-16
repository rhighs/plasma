/**
 * Allows plain-HTTP control planes on Android.
 *
 * Expo writes `android:usesCleartextTraffic="true"` only into the DEBUG
 * manifest, so a release APK refuses every `http://` request — including the
 * WebSocket the app's whole purpose depends on. A release build pointed at an
 * `http://` control plane therefore installs, opens, and can never connect,
 * with no error that names the cause.
 *
 * A self-hosted control plane on a LAN commonly has no TLS, so the release
 * build allows cleartext. A deployment behind HTTPS does not need this;
 * deleting it tightens the app but breaks LAN use.
 */
const { AndroidConfig, withAndroidManifest } = require("expo/config-plugins")

module.exports = function withCleartextTraffic(config) {
  return withAndroidManifest(config, (config) => {
    const application = AndroidConfig.Manifest.getMainApplicationOrThrow(config.modResults)
    application.$["android:usesCleartextTraffic"] = "true"
    return config
  })
}
