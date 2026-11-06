import type { EventApi } from "@plasma/client/effect/api"

export interface EventDomain extends Pick<EventApi<unknown>, "subscribe"> {}
