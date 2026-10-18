import type { Plugin } from "@supercode/plugin"
import { createBrowserChannel } from "./channel.ts"
import { bridgePort, EXTENSION_ORIGIN, PLUGIN_ID, stateFile } from "./config.ts"
import { type PluginState, registerBrowserTool } from "./tools.ts"

const TOKEN_KEY = "extension-token"

export default {
  id: PLUGIN_ID,
  async setup(ctx: Plugin.Context): Promise<Plugin.Cleanup> {
    const channel = await createBrowserChannel({
      port: bridgePort(),
      extensionOrigin: EXTENSION_ORIGIN,
      stateFile: stateFile(),
      location: ctx.location?.directory,
      log: (message) => console.log(`[${PLUGIN_ID}] ${message}`),
      readExtensionToken: async () => {
        const stored = await ctx.storage.get(TOKEN_KEY)
        return typeof stored === "string" && stored.length > 0 ? stored : undefined
      },
      onToken: async (value) => {
        await ctx.storage.set(TOKEN_KEY, value)
      },
    })

    const state: PluginState = { channel }
    const dispose = await registerBrowserTool(ctx, state)

    return async () => {
      await dispose()
      await channel.stop()
    }
  },
} satisfies Plugin.Plugin
