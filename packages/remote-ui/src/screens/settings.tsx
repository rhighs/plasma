import { useState } from "react"
import { Text, View } from "react-native"
import type { RemoteAccount } from "@supercode/schema/remote-account"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { Button, Chip, ErrorState, LoadingState, Note, PresenceDot, Row, Screen } from "../components/index.js"
import { machineStatusLabel } from "../components/machines.js"
import { epochMillis, message, relativeTime, useLoginSessions, useMachines } from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Account, machines and devices.
 *
 * Machines are not a screen of their own — they are a presence chip in the
 * session list — so the actions that exist per machine (unpair, and the
 * metadata-only statement) live here, next to the account they belong to.
 */
export interface SettingsScreenProps {
  readonly onPair: () => void
}

export function SettingsScreen(props: SettingsScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const machines = useMachines()
  const devices = useLoginSessions()
  const [error, setError] = useState<string | undefined>(undefined)
  const [busy, setBusy] = useState<string | undefined>(undefined)

  const unpair = (machineID: RemoteMachine.ID, name: string) => {
    setBusy(machineID)
    setError(undefined)
    remote.http.machines.revoke({ params: { id: machineID } }).then(
      () => {
        setBusy(undefined)
        machines.reload()
      },
      (failure: unknown) => {
        setBusy(undefined)
        setError(`Could not unpair ${name}: ${message(failure)}`)
      },
    )
  }

  const revokeDevice = (id: RemoteAccount.LoginSessionID) => {
    setBusy(id)
    setError(undefined)
    remote.http.account.sessions.revoke({ params: { id } }).then(
      () => {
        setBusy(undefined)
        devices.reload()
      },
      (failure: unknown) => {
        setBusy(undefined)
        setError(`Could not revoke that device: ${message(failure)}`)
      },
    )
  }

  return (
    <Screen title="Settings" subtitle={remote.session.account?.email ?? "Signed in"}>
      <View style={{ gap: theme.space.lg, padding: theme.space.lg }}>
        {error === undefined ? null : <Note tone="danger" title="That did not work">{error}</Note>}

        <View style={{ gap: theme.space.sm }}>
          <Heading label="Machines" />
          <Row>
            <Button label="Pair a machine" tone="secondary" onPress={props.onPair} />
          </Row>
          {machines.status === "loading" && machines.data === undefined ? (
            <LoadingState label="Reading your machines…" />
          ) : machines.status === "error" && machines.data === undefined ? (
            <ErrorState message={machines.error ?? "The control plane could not be reached"} onRetry={machines.reload} />
          ) : (machines.data ?? []).length === 0 ? (
            <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
              No machines are paired yet. Run `supercode remote pair` on a machine to add one.
            </Text>
          ) : (
            (machines.data ?? []).map((machine) => {
              const status = remote.presence[machine.id] ?? machine.status
              return (
                <View
                  key={machine.id}
                  style={{
                    backgroundColor: theme.background.surface,
                    borderColor: theme.border.default,
                    borderRadius: theme.radius.sm,
                    borderWidth: 1,
                    gap: theme.space.sm,
                    padding: theme.space.md,
                  }}
                >
                  <Row>
                    <PresenceDot status={status} />
                    <Text style={{ color: theme.text.primary, fontSize: theme.type.size.md }}>{machine.name}</Text>
                    <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
                      {machineStatusLabel(status)}
                      {status === "offline" ? ` · last seen ${relativeTime(epochMillis(machine.last_seen))}` : ""}
                    </Text>
                  </Row>
                  {machine.hostname === undefined ? null : (
                    <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
                      {[machine.hostname, machine.os, machine.arch, machine.version].filter((part) => part !== undefined).join(" · ")}
                    </Text>
                  )}
                  <Row>
                    {machine.metadata_only ? <Chip label="metadata only" tone="warning" /> : null}
                    <Button
                      label="Unpair"
                      tone="danger"
                      busy={busy === machine.id}
                      onPress={() => unpair(machine.id, machine.name)}
                    />
                  </Row>
                  {machine.metadata_only ? (
                    <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
                      This machine refuses content-bearing methods, so transcripts and diffs stay on the machine.
                    </Text>
                  ) : null}
                </View>
              )
            })
          )}
        </View>

        <View style={{ gap: theme.space.sm }}>
          <Heading label="Signed-in devices" />
          {devices.status === "loading" && devices.data === undefined ? (
            <LoadingState label="Reading your devices…" />
          ) : (
            (devices.data ?? []).map((device) => (
              <View key={device.id} style={{ alignItems: "center", flexDirection: "row", gap: theme.space.md, justifyContent: "space-between" }}>
                <View style={{ flexShrink: 1 }}>
                  <Text style={{ color: theme.text.primary, fontSize: theme.type.size.sm }}>
                    {device.label ?? device.platform ?? device.id}
                  </Text>
                  <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
                    last used {relativeTime(epochMillis(device.last_used))}
                  </Text>
                </View>
                <Button label="Revoke" tone="quiet" busy={busy === device.id} onPress={() => revokeDevice(device.id)} />
              </View>
            ))
          )}
        </View>

        <View style={{ gap: theme.space.sm }}>
          <Heading label="This app" />
          <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
            Notifications carry a machine, a session and a kind — never a prompt, a path or a title.
          </Text>
          <Row>
            <Button label="Sign out" tone="secondary" onPress={() => void remote.signOut()} />
          </Row>
        </View>
      </View>
    </Screen>
  )
}

function Heading(props: { readonly label: string }) {
  const theme = useTheme()
  return (
    <Text
      style={{
        color: theme.text.secondary,
        fontSize: theme.type.size.xs,
        fontWeight: theme.type.weight.semibold,
        letterSpacing: 0.5,
        textTransform: "uppercase",
      }}
    >
      {props.label}
    </Text>
  )
}
