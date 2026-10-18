import { useState } from "react"
import { Text, View } from "react-native"
import { normalizeUserCode, RemotePairing } from "@supercode/schema/remote-pairing"
import { useRemote } from "../remote/index.js"
import { Button, Note, Row, Screen, TextField } from "../components/index.js"
import { message, utcDateTime } from "../data/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Pairing approval: the human half of the device-code ceremony, and the one
 * consequential action this client performs.
 *
 * The account is already signed in, so this screen only has to show what the
 * request is before it is honored — machine name, host, key fingerprint — and
 * let the user approve or deny. The code names the request, so the fingerprint
 * is what tells the user it is the machine they think it is.
 *
 * The reference makes a consequential action deliberate the same way: state
 * exactly what happens and what does not, keep the safe choice beside the
 * committing one, and never leave a dead request looking answerable.
 */
export interface PairMachineScreenProps {
  readonly initialCode?: string
  readonly onApproved?: (machineName: string) => void
  readonly onBack?: () => void
}

export interface PairingOutcome {
  readonly tone: "info" | "success" | "warning"
  readonly title: string
  readonly body: string
}

/**
 * The state of a looked-up request that is no longer a decision: pairing is
 * settled, refused, or the code is spent. `pending` is the only status the
 * screen may offer Approve or Deny on, so everything else is answered here —
 * otherwise a spent request would still render a commit button.
 */
export function pairingOutcome(preview: {
  readonly status: RemotePairing.Status
  readonly machine_name: string
}): PairingOutcome | undefined {
  if (preview.status === "pending") return undefined
  if (preview.status === "approved") {
    return {
      tone: "success",
      title: "Machine paired",
      body: `${preview.machine_name} can now be reached from this account.`,
    }
  }
  if (preview.status === "denied") {
    return {
      tone: "info",
      title: "Request denied",
      body: "The machine reports the request as denied and stays unpaired.",
    }
  }
  if (preview.status === "expired") {
    return {
      tone: "warning",
      title: "The code expired",
      body: "The request expired before it was approved. Run `supercode remote pair` on the machine to start a new one.",
    }
  }
  return {
    tone: "warning",
    title: "The code was already used",
    body: "A request can only be answered once. Run `supercode remote pair` on the machine for a new code.",
  }
}

export function PairMachineScreen(props: PairMachineScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const [code, setCode] = useState(props.initialCode ?? "")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<{ readonly title: string; readonly detail: string } | undefined>(undefined)
  const [preview, setPreview] = useState<RemotePairing.Preview | undefined>(undefined)

  const normalized = normalizeUserCode(code)
  const outcome = preview === undefined ? undefined : pairingOutcome(preview)
  const request = preview !== undefined && outcome === undefined ? preview : undefined
  // The decision card is the only action while it is up, until the field is
  // edited away from the request being reviewed — otherwise a mistyped code
  // could only be corrected by answering the wrong request.
  const showLookup = request === undefined || normalized !== request.user_code

  const look = () => {
    setBusy(true)
    setError(undefined)
    remote.http.pairing.preview({ params: { userCode: RemotePairing.UserCode.make(normalized) } }).then(
      (result) => {
        setBusy(false)
        setPreview(result)
      },
      (failure: unknown) => {
        setBusy(false)
        setPreview(undefined)
        setError({
          title: "No pairing request",
          detail: `${message(failure)}. A request that expired, was denied, or was already approved cannot be looked up again — run \`supercode remote pair\` on the machine for a new code.`,
        })
      },
    )
  }

  /**
   * The code that was looked up answers the decision, not whatever is in the
   * field now: the user can edit the field while a request is on screen, and
   * approving must never commit a request that was not the one reviewed.
   */
  const decide = (previewed: RemotePairing.Preview, approve: boolean) => {
    setBusy(true)
    setError(undefined)
    remote.http.pairing.approve({ payload: { user_code: previewed.user_code, approve } }).then(
      (result) => {
        setBusy(false)
        setPreview(result)
        if (result.status === "approved") props.onApproved?.(result.machine_name)
      },
      (failure: unknown) => {
        setBusy(false)
        setError({
          title: approve ? "Could not approve the request" : "Could not deny the request",
          detail: message(failure),
        })
      },
    )
  }

  return (
    <Screen
      title="Pair a machine"
      subtitle="Run supercode remote pair on the machine, then enter the code it prints."
      header={props.onBack === undefined ? undefined : <Button label="Back" tone="quiet" onPress={props.onBack} />}
    >
      <View style={{ alignSelf: "center", gap: theme.space.lg, maxWidth: 520, padding: theme.space.lg, width: "100%" }}>
        <View style={{ gap: theme.space.xs }}>
          <TextField
            label="Pairing code"
            value={code}
            onChangeText={setCode}
            autoCapitalize="characters"
            disabled={busy}
            placeholder="XXXX-XXXX"
          />
          <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
            Eight characters, printed as XXXX-XXXX. Case and dashes do not matter.
          </Text>
        </View>
        {error === undefined ? null : (
          <Note tone="danger" title={error.title}>
            {error.detail}
          </Note>
        )}
        {outcome === undefined ? null : (
          <Note tone={outcome.tone} title={outcome.title}>
            {outcome.body}
          </Note>
        )}
        {request === undefined ? null : <PairingReview preview={request} busy={busy} onDecide={decide} />}
        {showLookup ? (
          <Row>
            <Button label="Look up request" onPress={look} busy={busy} disabled={normalized.length !== 9} />
          </Row>
        ) : null}
      </View>
    </Screen>
  )
}

/**
 * The decision itself. A dashed outline marks it as waiting on a person, the
 * consequence is spelled out before the buttons, and the safe answer sits
 * left of the one that grants access.
 */
function PairingReview(props: {
  readonly preview: RemotePairing.Preview
  readonly busy: boolean
  readonly onDecide: (preview: RemotePairing.Preview, approve: boolean) => void
}) {
  const theme = useTheme()
  const host = [props.preview.hostname, props.preview.os, props.preview.arch]
    .filter((part) => part !== undefined)
    .join(" · ")
  return (
    <View
      style={{
        backgroundColor: theme.background.raised,
        borderColor: theme.selection.emphasis,
        borderRadius: theme.radius.lg,
        borderStyle: "dashed",
        borderWidth: 1,
        gap: theme.space.md,
        padding: theme.space.lg,
      }}
    >
      <View style={{ gap: theme.space.xxs }}>
        <Text
          style={{ color: theme.text.primary, fontSize: theme.type.size.md, fontWeight: theme.type.weight.semibold }}
        >
          {props.preview.machine_name}
        </Text>
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
          {host === "" ? "No host details reported" : host}
        </Text>
      </View>
      <View style={{ gap: theme.space.xxs }}>
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>Pairing code</Text>
        <Text
          selectable
          style={{ color: theme.text.primary, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.medium }}
        >
          {props.preview.user_code}
        </Text>
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>Key fingerprint</Text>
        <Text selectable style={{ color: theme.formfield.text, fontSize: theme.type.size.sm }}>
          {props.preview.fingerprint}
        </Text>
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
          Identifies the key this machine registers, and stays the same when it pairs again.
        </Text>
      </View>
      <Text
        style={{
          color: theme.text.secondary,
          fontSize: theme.type.size.sm,
          lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
        }}
      >
        Approving lets this account reach {props.preview.machine_name}: its sessions are listed here, and its approval
        requests can be answered from this client. The machine keeps its own key and keeps running on its own.
      </Text>
      <Text style={{ color: theme.feedback.warning.text, fontSize: theme.type.size.sm }}>
        Only approve a request you just started on the machine itself.
      </Text>
      <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
        Request expires {utcDateTime(props.preview.expires_at)}.
      </Text>
      <Row>
        <Button
          label="Deny"
          tone="secondary"
          onPress={() => props.onDecide(props.preview, false)}
          disabled={props.busy}
        />
        <Button label="Approve" onPress={() => props.onDecide(props.preview, true)} busy={props.busy} />
      </Row>
    </View>
  )
}
