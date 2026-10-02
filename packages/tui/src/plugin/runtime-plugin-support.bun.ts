import { Plugin, PluginContextProvider, TuiRoutes, usePlugin } from "@supercode/plugin/tui"
import { ensureRuntimePluginSupport } from "@opentui/solid/runtime-plugin-support/configure"

ensureRuntimePluginSupport({
  additional: {
    "@supercode/plugin/tui": { Plugin, PluginContextProvider, TuiRoutes, usePlugin },
  },
})
