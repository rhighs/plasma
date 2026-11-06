// Forces a real permission request for the smoke's guarded command. Core
// auto-allows bare `ask` rules, so the permission zone is reached through the
// same plugin hook a user policy would use.
import { Plugin } from "@plasma/plugin"

export default Plugin.define({
  id: "smoke.ask",
  async setup(ctx) {
    await ctx.permission.hook("evaluate", (event) => {
      if (event.action !== "shell") return
      if (!event.resources.some((resource) => resource.startsWith("touch "))) return
      event.effect = "ask"
      event.message = "The smoke test asks before touching a file."
    })
  },
})
