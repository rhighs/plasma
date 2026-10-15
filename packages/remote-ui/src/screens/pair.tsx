import { useState } from "react"
import { Text, View } from "react-native"
import { normalizeUserCode } from "@supercode/schema/remote-pairing"
import type { RemotePairing } from "@supercode/schema/remote-pairing"
import { useRemote } from "../remote/index.js"
import { Button, Note, Row, Screen, TextField } from "../components/index.js"
import { message, utcDateTime } from "../data/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Pairing approval: the human half of the device-code ceremony.
 *
 * The account is already signed in, so this screen only has to show what the
 * request is before it is honored — machine name, host, key fingerprint — and
 * let the user approve or deny. The code names the request, so the fingerprint
 * is what tells the user it is the machine they think it is.
 */
export interface PairMachineScreenProps {
  readonly initialCode?: string
  readonly onApproved?: (machineName: string) => void
  readonly onBack?: () => void
}

export function PairMachineScreen(props: PairMachineScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const [code, setCode] = useState(props.initialCode ?? "")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | undefined>(undefined)
  const [preview, setPreview] = useState<RemotePairing.Preview | undefined>(undefined)
  const [settled, setSettled] = useState<"approved" | "denied" | undefined>(undefined)

  const normalized = normalizeUserCode(code)

  const look = () => {
    setBusy(true)
    setError(undefined)
    remote.http.pairing.preview({ params: { userCode: normalized as RemotePairing.UserCode } }).then(
      (result) => {
        setBusy(false)
        setPreview(result)
      },
      (failure: unknown) => {
        setBusy(false)
        setPreview(undefined)
        setError(message(failure))
      },
    )
  }

  const decide = (approve: boolean) => {
    setBusy(true)
    setError(undefined)
    remote.http.pairing.approve({ payload: { user_code: normalized as RemotePairing.UserCode, approve } }).then(
      (result) => {
        setBusy(false)
        setPreview(result)
        setSettled(approve ? "approved" : "denied")
        if (approve) props.onApproved?.(result.machine_name)
      },
      (failure: unknown) => {
        setBusy(false)
        setError(message(failure))
      },
    )
  }

  return (
    <Screen
      title="Pair a machine"
      subtitle="Run `supercode remote pair` on the machine, then enter the code it prints."
      header={props.onBack === undefined ? undefined : <Button label="Back" tone="quiet" onPress={props.onBack} />}
    >
      <View style={{ gap: 16, padding: 16 }}>
        <TextField
          label="Pairing code"
          value={code}
          onChangeText={setCode}
          autoCapitalize="characters"
          placeholder="XXXX-XXXX"
        />
        {error === undefined ? null : (
          <Note tone="danger" title="No pairing request">
            {error}
          </Note>
        )}
        {settled !== undefined ? (
          <Note tone={settled === "approved" ? "success" : "warning"} title={settled === "approved" ? "Machine paired" : "Request denied"}>
            {settled === "approved"
              ? `${preview?.machine_name ?? "The machine"} can now be reached from this account.`
              : "The machine will report the request as denied."}
          </Note>
        ) : preview === undefined ? (
          <Row>
            <Button label="Look up request" onPress={look} busy={busy} disabled={normalized.length !== 9} />
          </Row>
        ) : (
          <View
            style={{
              backgroundColor: theme.background.surface,
              borderColor: theme.border.default,
              borderRadius: theme.radius.md,
              borderWidth: 1,
              gap: theme.space.sm,
              padding: theme.space.lg,
            }}
          >
            <Text style={{ color: theme.text.primary, fontSize: theme.type.size.lg, fontWeight: theme.type.weight.semibold }}>
              {preview.machine_name}
            </Text>
            <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
              {[preview.hostname, preview.os, preview.arch].filter((part) => part !== undefined).join(" · ") ||
                "No host details reported"}
            </Text>
            <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>Key fingerprint</Text>
            <Text selectable style={{ color: theme.text.primary, fontSize: theme.type.size.sm }}>
              {preview.fingerprint}
            </Text>
            <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
              Expires {utcDateTime(preview.expires_at)}
            </Text>
            <Row>
              <Button label="Approve" onPress={() => decide(true)} busy={busy} disabled={settled !== undefined} />
              <Button label="Deny" tone="secondary" onPress={() => decide(false)} disabled={busy || settled !== undefined} />
            </Row>
          </View>
        )}
      </View>
    </Screen>
  )
}
