import { Bus } from "@supercode/core/bus"
import { ID, type Payload } from "@supercode/schema/event"
import { Effect, Layer } from "effect"

export const recordingBus = () => {
  const events: { type: string; data: unknown }[] = []
  const layer = Layer.mock(Bus.Service, {
    publish: (definition, data) =>
      Effect.sync(() => {
        events.push({ type: definition.type, data })
        return { id: ID.create(), type: definition.type, data } as Payload<typeof definition>
      }),
  })
  return { events, layer }
}
