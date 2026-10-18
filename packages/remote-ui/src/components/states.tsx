import type { ReactNode } from "react"
import { ActivityIndicator, Pressable, Text, View } from "react-native"
import type { Connection } from "@supercode/remote-client"
import { useTheme } from "../theme/index.js"
import { Button } from "./primitives.js"

/** Nothing to show yet, and the reason why — never a blank panel. */
export function LoadingState(props: { readonly label: string }) {
  const theme = useTheme()
  return (
    <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm, padding: theme.space.lg }}>
      <ActivityIndicator color={theme.text.muted} />
      <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>{props.label}</Text>
    </View>
  )
}

export function ErrorState(props: { readonly message: string; readonly onRetry?: () => void }) {
  const theme = useTheme()
  return (
    <View style={{ gap: theme.space.md, padding: theme.space.lg }}>
      <Text style={{ color: theme.feedback.danger.text, fontSize: theme.type.size.md }}>{props.message}</Text>
      {props.onRetry === undefined ? null : <Button label="Try again" tone="secondary" onPress={props.onRetry} />}
    </View>
  )
}

export interface EmptyStateProps {
  readonly title: string
  readonly body?: string
  readonly action?: { readonly label: string; readonly onPress: () => void }
}

export function EmptyState(props: EmptyStateProps) {
  const theme = useTheme()
  return (
    <View style={{ gap: theme.space.sm, padding: theme.space.lg }}>
      <Text style={{ color: theme.text.primary, fontSize: theme.type.size.md, fontWeight: theme.type.weight.medium }}>
        {props.title}
      </Text>
      {props.body === undefined ? null : (
        <Text
          style={{
            color: theme.text.secondary,
            fontSize: theme.type.size.sm,
            lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
          }}
        >
          {props.body}
        </Text>
      )}
      {props.action === undefined ? null : (
        <View style={{ flexDirection: "row" }}>
          <Button label={props.action.label} tone="secondary" onPress={props.action.onPress} />
        </View>
      )}
    </View>
  )
}

/**
 * A stated condition: an explanation, a policy refusal, an outage note. The
 * four tones are the four feedback roles and nothing else uses them.
 */
export function Note(props: {
  readonly tone: "info" | "success" | "warning" | "danger"
  readonly title?: string
  readonly children: ReactNode
}) {
  const theme = useTheme()
  const feedback = theme.feedback[props.tone]
  return (
    <View
      style={{
        backgroundColor: feedback.background,
        borderColor: feedback.border,
        borderRadius: theme.radius.sm,
        borderWidth: 1,
        gap: theme.space.xs,
        padding: theme.space.md,
      }}
    >
      {props.title === undefined ? null : (
        <Text style={{ color: feedback.text, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.semibold }}>
          {props.title}
        </Text>
      )}
      <Text style={{ color: feedback.text, fontSize: theme.type.size.sm }}>{props.children}</Text>
    </View>
  )
}

export interface ConnectionState {
  readonly status: Connection.Status
  readonly attempt: number
  readonly error?: string
}

/**
 * The connection's own state, in the repository's honesty convention: a dropped
 * socket is a connection state and is never rendered as work failing. A view
 * whose data is stale says so rather than presenting it as current.
 */
export function ConnectionStatusLine(props: { readonly state: ConnectionState; readonly onResync?: () => void }) {
  const theme = useTheme()
  const { state } = props
  const label =
    state.status === "connected"
      ? "Connected"
      : state.status === "connecting"
        ? "Connecting…"
        : `Reconnecting (attempt ${state.attempt})`
  const color =
    state.status === "connected"
      ? theme.feedback.success.text
      : state.status === "connecting"
        ? theme.text.muted
        : theme.feedback.warning.text
  const trailing =
    state.status === "connected"
      ? undefined
      : state.status === "connecting"
        ? "live updates have not started"
        : "showing the last known state"

  return (
    <View style={{ alignItems: "center", flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
      <Text style={{ color, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.medium }}>{label}</Text>
      {trailing === undefined ? null : (
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>— {trailing}</Text>
      )}
      {state.status === "reconnecting" && props.onResync !== undefined ? (
        <Pressable accessibilityRole="button" onPress={props.onResync}>
          <Text style={{ color: theme.text.link, fontSize: theme.type.size.sm }}>Retry now</Text>
        </Pressable>
      ) : null}
      {state.error === undefined || state.status === "connected" ? null : (
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>{state.error}</Text>
      )}
    </View>
  )
}
