import { SystemStatus } from "./system-status"

export function Reconnecting(props: { managed?: boolean }) {
  return (
    <SystemStatus
      label={props.managed ? "restarting service" : "reconnecting"}
      detail={props.managed ? "session will resume" : "server unavailable · session will resume"}
    />
  )
}
