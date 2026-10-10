import { Plugin, TuiRoutes } from "@supercode/plugin/tui"
import { roomToOpen } from "./room-open.js"

export default Plugin.define({
  id: "supercode.rooms",
  setup(context) {
    const root = (sessionID: string) => context.data.session.root(sessionID)
    // A room created for the tree the user is viewing opens itself, so the introductions land in view.
    const dispose = context.data.on("channel.created", (event) => {
      const target = roomToOpen(event.data, context.ui.router.current(), root)
      if (target)
        context.ui.router.navigate({
          type: "plugin",
          name: TuiRoutes.conversations,
          data: { sessionID: target.sessionID, channelID: target.channelID },
        })
    })
    return () => dispose()
  },
})
