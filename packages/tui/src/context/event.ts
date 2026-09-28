import type { SupercodeEvent } from "@supercode/client"
import { useClient } from "./client"

type EventMetadata = {
  directory: string | undefined
}
type SupercodeEventMap = { [Type in SupercodeEvent["type"]]: Extract<SupercodeEvent, { type: Type }> }

export function useEvent() {
  const client = useClient()

  function subscribe(handler: (event: SupercodeEvent, metadata: EventMetadata) => void) {
    return client.event.listen(({ details }) => {
      if (details.type === "server.connected") return
      handler(details, { directory: details.location?.directory })
    })
  }

  function on<T extends SupercodeEvent["type"]>(
    type: T,
    handler: (event: SupercodeEventMap[T], metadata: EventMetadata) => void,
  ) {
    return client.event.on(type, (event) => {
      handler(event, { directory: event.location?.directory })
    })
  }

  return {
    subscribe,
    on,
  }
}
