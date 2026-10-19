import { useCallback, useEffect, useRef, useState } from "react"
import { SUPERCODE_CONNECTION_CHANGE_EVENT } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { listSupercodeMcp, type SupercodeMcpServer } from "./supercodeMcp"

export function useSupercodeMcp(directory: string, enabled = true) {
  const [servers, setServers] = useState<SupercodeMcpServer[]>([])
  const [loading, setLoading] = useState(enabled)
  const [error, setError] = useState("")
  const generation = useRef(0)

  const refresh = useCallback(async () => {
    const request = ++generation.current
    setLoading(true)
    setError("")
    // Do not show old-location or old-server rows during a new request.
    setServers([])
    try {
      const next = await listSupercodeMcp(directory)
      if (generation.current === request) setServers(next)
    } catch {
      if (generation.current === request)
        setError("Supercode MCP status unavailable. Check the server connection and retry.")
    } finally {
      if (generation.current === request) setLoading(false)
    }
  }, [directory])

  useEffect(() => {
    if (!enabled) return
    void refresh()
    const onConnection = () => void refresh()
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
    window.addEventListener("focus", onConnection)
    return () => {
      generation.current += 1
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
      window.removeEventListener("focus", onConnection)
    }
  }, [enabled, refresh])

  return { servers: enabled ? servers : [], loading: enabled && loading, error: enabled ? error : "", refresh }
}
