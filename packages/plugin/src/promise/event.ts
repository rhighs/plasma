import type { EventApi } from "@plasma/client/promise/api"

export interface EventDomain extends Pick<EventApi, "subscribe"> {}
