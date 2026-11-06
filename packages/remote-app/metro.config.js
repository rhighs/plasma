// The repository imports with Node-style `.js` specifiers pointing at TypeScript
// sources — the convention the rest of the workspace uses and that `tsgo`
// resolves. Metro does not remap them, so a relative `./x.js` becomes
// `./x` and Metro's own source extensions take over from there.
const { getDefaultConfig } = require("expo/metro-config")

const config = getDefaultConfig(__dirname)

config.resolver.resolveRequest = (context, moduleName, platform) => {
  if (moduleName.startsWith(".") && moduleName.endsWith(".js")) {
    return context.resolveRequest(context, moduleName.slice(0, -3), platform)
  }
  return context.resolveRequest(context, moduleName, platform)
}

module.exports = config
