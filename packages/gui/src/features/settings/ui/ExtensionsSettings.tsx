import type { ExtensionEntry } from "@supercode/client"
import { useEffect, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"

type Client = Pick<
  SupercodeTransport,
  "connect" | "extensions" | "setExtensionEnabled" | "setExtensionGrant" | "uninstallExtension"
>

const STATUS: Record<ExtensionEntry["status"], string> = {
  active: "Active",
  disabled: "Disabled",
  "needs-grant": "Needs permissions",
  corrupt: "Corrupt, will not load",
  incompatible: "Needs a newer Supercode",
}

export function ExtensionsSettings({ transport }: { transport?: Client }) {
  const [client] = useState<Client>(() => transport ?? createSupercodeTransport())
  const [revision, setRevision] = useState(0)
  const [list, setList] = useState<ExtensionEntry[]>()
  const [error, setError] = useState("")
  const [confirm, setConfirm] = useState<string>()

  useEffect(() => {
    const onConnection = () => setRevision((value) => value + 1)
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
    return () => window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
  }, [])

  useEffect(() => {
    let live = true
    setError("")
    void client
      .connect()
      .then((state) => {
        if (state !== "connected") throw new Error("unavailable")
        return client.extensions()
      })
      .then((next) => live && setList(next))
      .catch(() => live && setError("Extensions unavailable. Check the server connection."))
    return () => {
      live = false
    }
  }, [client, revision])

  const replace = (next: ExtensionEntry) => setList((cur) => cur?.map((e) => (e.id === next.id ? next : e)))
  const run = (fn: () => Promise<void>) => {
    setError("")
    fn().catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)))
  }

  return (
    <div className="flex w-full max-w-2xl flex-col gap-3">
      {list?.length === 0 ? (
        <p className="text-[12px] text-content/60">
          No extensions installed. Install one from a folder with <code>supercode extension install &lt;path&gt;</code>.
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-[12px] text-content/70">
          {error}
        </p>
      ) : null}
      {list?.map((e) => (
        <section key={e.id} aria-label={e.name} className="flex flex-col gap-2 rounded-md border border-content/10 p-3">
          <div className="flex items-center justify-between gap-2">
            <div className="min-w-0">
              <div className="truncate text-[13px] text-content">
                {e.name} <span className="text-content/55">{e.version}</span>
              </div>
              <div className="text-[12px] text-content/60">
                {e.id}, {STATUS[e.status]}
              </div>
            </div>
            <div className="flex shrink-0 gap-2">
              <SecondaryButton
                onClick={() => run(async () => replace(await client.setExtensionEnabled(e.id, !e.enabled)))}
              >
                {e.enabled ? "Disable" : "Enable"}
              </SecondaryButton>
              {confirm === e.id ? (
                <SecondaryButton
                  onClick={() =>
                    run(async () => {
                      await client.uninstallExtension(e.id)
                      setConfirm(undefined)
                      setList((cur) => cur?.filter((x) => x.id !== e.id))
                    })
                  }
                >
                  Confirm uninstall
                </SecondaryButton>
              ) : (
                <SecondaryButton onClick={() => setConfirm(e.id)}>Uninstall</SecondaryButton>
              )}
            </div>
          </div>
          {e.description ? <p className="text-[12px] text-content/70">{e.description}</p> : null}
          {e.requested.length > 0 ? (
            <fieldset className="flex flex-wrap gap-x-4 gap-y-1">
              <legend className="text-[12px] text-content/60">Permissions</legend>
              {e.requested.map((p) => (
                <label key={p} className="flex items-center gap-1.5 text-[12px] text-content">
                  <input
                    type="checkbox"
                    checked={e.grants.includes(p)}
                    onChange={(ev) =>
                      run(async () => replace(await client.setExtensionGrant(e.id, p, ev.target.checked)))
                    }
                  />
                  {p}
                </label>
              ))}
            </fieldset>
          ) : null}
        </section>
      ))}
    </div>
  )
}
