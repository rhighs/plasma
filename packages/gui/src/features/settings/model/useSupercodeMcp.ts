import { useCallback, useEffect, useRef, useState } from "react"
import {
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeMcpAction,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  actSupercodeMcp,
  addSupercodeMcp,
  authSupercodeMcp,
  listSupercodeMcp,
  parseSupercodeMcpConfig,
  type SupercodeMcpServer,
} from "./supercodeMcp"

export function useSupercodeMcp(directory: string, enabled = true) {
  const [servers, setServers] = useState<SupercodeMcpServer[]>([])
  const [loading, setLoading] = useState(enabled)
  const [error, setError] = useState("")
  const [busy, setBusy] = useState("")
  const [actionError, setActionError] = useState("")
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

  const mutate = useCallback(
    async (name: string, fn: () => Promise<void>) => {
      setBusy(name)
      setActionError("")
      try {
        await fn()
        await refresh()
        return true
      } catch {
        setActionError(`Could not update ${name}. The server may have restarted or the entry no longer exists.`)
        await refresh()
        return false
      } finally {
        setBusy("")
      }
    },
    [refresh],
  )

  const act = useCallback(
    (name: string, action: SupercodeMcpAction) => mutate(name, () => actSupercodeMcp(directory, name, action)),
    [directory, mutate],
  )

  const auth = useCallback(
    async (name: string, integrationID: string) => {
      setBusy(name)
      setActionError("")
      try {
        await authSupercodeMcp(directory, integrationID)
        await refresh()
        return true
      } catch (err) {
        setActionError(err instanceof Error ? err.message : `Could not sign in to ${name}.`)
        await refresh()
        return false
      } finally {
        setBusy("")
      }
    },
    [directory, refresh],
  )

  const add = useCallback(
    async (name: string, text: string) => {
      try {
        parseSupercodeMcpConfig(text)
      } catch (err) {
        setActionError(
          err instanceof SyntaxError
            ? "Configuration is not valid JSON"
            : err instanceof Error
              ? err.message
              : "Invalid configuration",
        )
        return false
      }
      return mutate(name, () => addSupercodeMcp(directory, name, text))
    },
    [directory, mutate],
  )

  return {
    servers: enabled ? servers : [],
    loading: enabled && loading,
    error: enabled ? error : "",
    refresh,
    busy,
    actionError,
    act,
    auth,
    add,
  }
}
