import { useState, type ReactNode } from "react"
import { Switch, Text, View } from "react-native"
import type { RemoteAccount } from "@supercode/schema/remote-account"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { Button, Chip, Divider, ErrorState, LoadingState, Note, PresenceDot, Row, Screen } from "../components/index.js"
import { machineStatusLine, presenceColor } from "../components/machines.js"
import { epochMillis, message, relativeTime, useLoginSessions, useMachines } from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Settings: the account, the machines, the devices, and what this app does.
 *
 * The reference replaces its rail with a grouped settings nav and puts each
 * topic in a titled card of labelled rows with a description under the label. A
 * phone has no rail to replace, so the groups stack into one page — the card
 * and row shape is what carries, along with the rule that a consequential
 * action states its consequence before its button.
 *
 * Three facts about a machine are worth stating precisely and one of them the
 * control plane cannot serve yet. Pairing information is served (`machine.get`
 * and the index carry the id, the host, the version, the generation and the
 * pairing time); the metadata-only policy is served; the key *fingerprint* is
 * shown during pairing and is not served per machine afterwards. This screen
 * says which is which rather than hiding the gap behind a label, because the
 * fingerprint is the one thing a person uses to tell two machines apart.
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
  const [confirming, setConfirming] = useState<string | undefined>(undefined)

  const unpair = (machineID: RemoteMachine.ID, name: string) => {
    setBusy(machineID)
    setError(undefined)
    remote.http.machines.revoke({ params: { id: machineID } }).then(
      () => {
        setBusy(undefined)
        setConfirming(undefined)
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
    <Screen
      title="Settings"
      subtitle={remote.session.account?.email ?? "Signed in"}
      header={
        // The machine-level settings stay where they are: the relay carries
        // session work and nothing else, so a client that offered provider or
        // permission settings would be offering something it cannot reach.
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
          Providers, models and permissions are configured on each machine. This page configures the account, the
          machines and this device.
        </Text>
      }
    >
      <View style={{ gap: theme.space.xl, padding: theme.space.lg }}>
        {error === undefined ? null : (
          <Note tone="danger" title="That did not work">
            {error}
          </Note>
        )}

        <SettingsGroup title="Account" description="The account every machine on this page is paired to.">
          <SettingsRow label="Email" description="The identity a pairing request is approved by.">
            <Text selectable style={{ color: theme.text.primary, fontSize: theme.type.size.md }}>
              {remote.session.account?.email ?? "Not reported"}
            </Text>
          </SettingsRow>
          <SettingsRow label="Account id" description="What the control plane calls this account.">
            <Text selectable style={{ color: theme.formfield.text, fontSize: theme.type.size.sm }}>
              {remote.session.account?.id ?? "Not reported"}
            </Text>
          </SettingsRow>
          {remote.session.account === undefined ? null : (
            <SettingsRow label="Created" description="When this account first signed in.">
              <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
                {relativeTime(epochMillis(remote.session.account.created))}
              </Text>
            </SettingsRow>
          )}
        </SettingsGroup>

        <SettingsGroup
          title="Machines"
          description="Each machine holds its own key. The control plane routes to it and never holds a copy of what runs on it."
          action={<Button label="Pair a machine" tone="secondary" onPress={props.onPair} />}
        >
          {machines.status === "loading" && machines.data === undefined ? (
            <LoadingState label="Reading your machines…" />
          ) : machines.status === "error" && machines.data === undefined ? (
            <ErrorState
              message={machines.error ?? "The control plane could not be reached"}
              onRetry={machines.reload}
            />
          ) : (machines.data ?? []).length === 0 ? (
            <SettingsRow
              label="No machine is paired"
              description="Run `supercode remote pair` on a machine and approve the code it prints. The machine dials out, so nothing needs an inbound port."
            />
          ) : (
            (machines.data ?? []).map((machine, index) => (
              <View key={machine.id}>
                {index === 0 ? null : <Divider />}
                <MachineDetail
                  machine={machine}
                  status={remote.presence[machine.id] ?? machine.status}
                  busy={busy === machine.id}
                  confirming={confirming === machine.id}
                  onAsk={() => setConfirming(machine.id)}
                  onCancel={() => setConfirming(undefined)}
                  onConfirm={() => unpair(machine.id, machine.name)}
                />
              </View>
            ))
          )}
        </SettingsGroup>

        <SettingsGroup
          title="Audit trail"
          description="What the control plane records about this account's remote access."
        >
          <SettingsRow
            label="Recorded"
            description="Every pairing and unpairing, every revoked device, and every relayed command a client sends is recorded with the actor, the action, the target and the result."
          />
          <SettingsRow
            label="Never recorded"
            description="No payload. The audit interface has no field for one, so a prompt's text, a file's contents and a diff cannot reach the table even by mistake."
          />
          <SettingsRow
            label="Reading the trail from here"
            description="Not served to a client yet. Until it is, this page states the policy rather than pretending to show history: the control plane serves machines, devices, workspaces and sessions, and no audit rows."
          />
        </SettingsGroup>

        <SettingsGroup
          title="Signed-in devices"
          description="Every device with a login session on this account, this one included."
        >
          {devices.status === "loading" && devices.data === undefined ? (
            <LoadingState label="Reading your devices…" />
          ) : devices.status === "error" && devices.data === undefined ? (
            <ErrorState message={devices.error ?? "The control plane could not be reached"} onRetry={devices.reload} />
          ) : (devices.data ?? []).length === 0 ? (
            <SettingsRow
              label="No other device"
              description="This login session is the only one the control plane reports."
            />
          ) : (
            (devices.data ?? []).map((device, index) => (
              <View key={device.id}>
                {index === 0 ? null : <Divider />}
                <SettingsRow
                  label={device.label ?? device.platform ?? device.id}
                  description={`Last used ${relativeTime(epochMillis(device.last_used))} · expires ${relativeTime(epochMillis(device.expires))}`}
                >
                  <Button
                    label="Revoke"
                    tone="danger"
                    busy={busy === device.id}
                    onPress={() => revokeDevice(device.id)}
                  />
                </SettingsRow>
              </View>
            ))
          )}
        </SettingsGroup>

        <SettingsGroup title="This app">
          <SettingsRow
            label="Notifications"
            description="A payload carries a machine, a session and a kind — never a prompt, a path or a title. An approval's tap opens the inbox filtered to that session; finished or failed work opens the session itself."
          />
          <SettingsRow
            label="Session"
            description="Signing out revokes this device's login session only; the machines stay paired to the account."
          >
            <Button label="Sign out" tone="secondary" onPress={() => void remote.signOut()} />
          </SettingsRow>
        </SettingsGroup>
      </View>
    </Screen>
  )
}

/**
 * One machine, expanded in place rather than behind a second route: a phone
 * shows a session or a diff as a destination, but a settings detail is a few
 * sentences and pushing a route for them would hide the list behind it.
 */
function MachineDetail(props: {
  readonly machine: RemoteMachine.Info
  readonly status: RemoteMachine.Status
  readonly busy: boolean
  readonly confirming: boolean
  readonly onAsk: () => void
  readonly onCancel: () => void
  readonly onConfirm: () => void
}) {
  const theme = useTheme()
  const { machine } = props
  const host = [machine.hostname, machine.os, machine.arch].filter((part) => part !== undefined).join(" · ")
  const statusLine = machineStatusLine(props.status, epochMillis(machine.last_seen))
  return (
    <View style={{ gap: theme.space.sm, padding: theme.space.md }}>
      <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm }}>
        <PresenceDot status={props.status} />
        <Text
          numberOfLines={1}
          style={{
            color: theme.text.primary,
            flex: 1,
            fontSize: theme.type.size.lg,
            fontWeight: theme.type.weight.medium,
          }}
        >
          {machine.name}
        </Text>
        <Text style={{ color: presenceColor(theme, props.status), fontSize: theme.type.size.sm }}>{statusLine}</Text>
      </View>
      <Row>
        {machine.metadata_only ? <Chip label="metadata only" tone="warning" /> : null}
        {props.status === "revoked" ? <Chip label="unpaired" tone="danger" /> : null}
      </Row>

      <SettingsRow label="Host" description="What the machine reported when it paired.">
        <Text numberOfLines={1} style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
          {host === "" ? "Not reported" : host}
        </Text>
      </SettingsRow>
      <SettingsRow label="Paired" description="Pairing time on the control plane.">
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
          {relativeTime(epochMillis(machine.created))}
        </Text>
      </SettingsRow>
      <SettingsRow label="Machine id" description="What a relayed request names, and what a link to a session carries.">
        <Text selectable style={{ color: theme.formfield.text, fontSize: theme.type.size.sm }}>
          {machine.id}
        </Text>
      </SettingsRow>
      <SettingsRow label="Connector" description="The version the machine runs, and the generation of its key.">
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
          {machine.version ?? "version not reported"} · key generation {machine.generation}
        </Text>
      </SettingsRow>
      <SettingsRow
        label="Key fingerprint"
        description="Shown while pairing, and the only way to tell two machines apart by eye. The control plane does not serve it per machine yet, so this page cannot repeat it after the fact."
      >
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>Not served</Text>
      </SettingsRow>

      {/* The policy row keeps a real control, disabled, plus the reason: a
          sentence that says a switch exists somewhere else is worse than a
          switch that says it cannot be moved here. */}
      <SettingsRow
        label="Metadata only"
        description="A metadata-only machine refuses the methods whose payloads are the work itself — prompts, transcripts, diffs. Titles, paths and interrupts are still relayed. The control plane's client API does not offer the change yet, so the switch states the policy rather than moving it."
      >
        <Switch
          accessibilityLabel="Metadata only, cannot be changed from this client"
          disabled
          value={machine.metadata_only}
          trackColor={{ false: theme.action.disabled, true: theme.status.needsInput }}
        />
      </SettingsRow>

      {props.confirming ? (
        <Decision
          title={`Unpair ${machine.name}?`}
          body="This revokes every key the machine holds, closes its connections and clears its rows from the index. Sessions keep running on the machine itself, and a session you hold a link to stops resolving here until the machine is paired again."
          confirmLabel="Unpair"
          busy={props.busy}
          onCancel={props.onCancel}
          onConfirm={props.onConfirm}
        />
      ) : (
        <Row>
          <Button label="Unpair" tone="danger" onPress={props.onAsk} />
        </Row>
      )}
    </View>
  )
}

/**
 * The consequence and its two answers, in place. The reference does this in a
 * dialog; the research is explicit that a system alert is a no-op on web, so a
 * decision that lives in the row is the version that works on all three.
 */
function Decision(props: {
  readonly title: string
  readonly body: string
  readonly confirmLabel: string
  readonly busy: boolean
  readonly onCancel: () => void
  readonly onConfirm: () => void
}) {
  const theme = useTheme()
  return (
    <View
      style={{
        backgroundColor: theme.background.raised,
        borderColor: theme.selection.emphasis,
        borderRadius: theme.radius.lg,
        borderStyle: "dashed",
        borderWidth: 1,
        gap: theme.space.md,
        padding: theme.space.md,
      }}
    >
      <Text style={{ color: theme.text.primary, fontSize: theme.type.size.lg, fontWeight: theme.type.weight.semibold }}>
        {props.title}
      </Text>
      <Text
        style={{
          color: theme.text.secondary,
          fontSize: theme.type.size.sm,
          lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
        }}
      >
        {props.body}
      </Text>
      <Row>
        <Button label="Keep it" tone="secondary" onPress={props.onCancel} disabled={props.busy} />
        <Button label={props.confirmLabel} tone="danger" busy={props.busy} onPress={props.onConfirm} />
      </Row>
    </View>
  )
}

/**
 * A titled card of related settings — the reference's Group, which is what
 * keeps a settings page reading as a handful of topics rather than one list.
 */
function SettingsGroup(props: {
  readonly title: string
  readonly description?: string
  readonly action?: ReactNode
  readonly children: ReactNode
}) {
  const theme = useTheme()
  return (
    <View style={{ gap: theme.space.sm }}>
      <View style={{ gap: theme.space.xxs }}>
        <Text
          style={{ color: theme.text.primary, fontSize: theme.type.size.lg, fontWeight: theme.type.weight.semibold }}
        >
          {props.title}
        </Text>
        {props.description === undefined ? null : (
          <Text
            style={{
              color: theme.text.muted,
              fontSize: theme.type.size.sm,
              lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
            }}
          >
            {props.description}
          </Text>
        )}
        {props.action === undefined ? null : <View style={{ paddingTop: theme.space.xs }}>{props.action}</View>}
      </View>
      <View
        style={{
          backgroundColor: theme.background.surface,
          borderColor: theme.border.subtle,
          borderRadius: theme.radius.lg,
          borderWidth: 1,
          overflow: "hidden",
        }}
      >
        {props.children}
      </View>
    </View>
  )
}

/** A labelled row with a description under the label and its control at the end. */
function SettingsRow(props: { readonly label: string; readonly description?: string; readonly children?: ReactNode }) {
  const theme = useTheme()
  return (
    <View style={{ gap: theme.space.xs, padding: theme.space.md }}>
      <Text style={{ color: theme.text.primary, fontSize: theme.type.size.md, fontWeight: theme.type.weight.medium }}>
        {props.label}
      </Text>
      {props.description === undefined ? null : (
        <Text
          style={{
            color: theme.text.muted,
            fontSize: theme.type.size.sm,
            lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
          }}
        >
          {props.description}
        </Text>
      )}
      {props.children === undefined ? null : <View style={{ paddingTop: theme.space.xxs }}>{props.children}</View>}
    </View>
  )
}
