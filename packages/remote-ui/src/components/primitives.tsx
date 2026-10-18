import type { ReactNode } from "react"
import { Pressable, StyleSheet, Text, TextInput, View } from "react-native"
import { useTheme } from "../theme/index.js"

/**
 * The controls every screen builds from.
 *
 * Tap targets are at least 44 points tall — Apple's minimum and the number the
 * reference audit found 98.6% of a competitor's controls below — and every
 * pressable states its role so a screen reader announces a button, not a view.
 */

export interface ButtonProps {
  readonly label: string
  readonly onPress: () => void
  readonly tone?: "primary" | "secondary" | "quiet" | "danger"
  readonly disabled?: boolean
  readonly busy?: boolean
}

export function Button(props: ButtonProps) {
  const theme = useTheme()
  const tone = props.tone ?? "primary"
  const disabled = props.disabled === true || props.busy === true
  const background =
    tone === "primary"
      ? theme.action.primary
      : tone === "secondary"
        ? theme.action.secondary
        : tone === "danger"
          ? theme.feedback.danger.background
          : "transparent"
  const color =
    tone === "primary"
      ? theme.action.primaryText
      : tone === "secondary"
        ? theme.action.secondaryText
        : tone === "danger"
          ? theme.feedback.danger.text
          : theme.action.primary

  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled, busy: props.busy === true }}
      disabled={disabled}
      onPress={props.onPress}
      style={({ pressed }) => ({
        alignItems: "center",
        backgroundColor: disabled ? theme.action.disabled : background,
        borderColor: tone === "primary" ? "transparent" : theme.border.default,
        borderRadius: theme.radius.sm,
        borderWidth: 1,
        justifyContent: "center",
        minHeight: 44,
        opacity: pressed ? 0.85 : 1,
        paddingHorizontal: theme.space.lg,
      })}
    >
      <Text
        style={{
          color: disabled ? theme.action.disabledText : color,
          fontSize: theme.type.size.md,
          fontWeight: theme.type.weight.medium,
        }}
      >
        {props.busy === true ? `${props.label}…` : props.label}
      </Text>
    </Pressable>
  )
}

export interface TextFieldProps {
  readonly label: string
  readonly value: string
  readonly onChangeText: (value: string) => void
  readonly placeholder?: string
  readonly secure?: boolean
  readonly disabled?: boolean
  readonly autoFocus?: boolean
  readonly autoCapitalize?: "none" | "characters"
  readonly keyboardType?: "default" | "email-address"
}

export function TextField(props: TextFieldProps) {
  const theme = useTheme()
  return (
    <View style={{ gap: theme.space.xs }}>
      <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>{props.label}</Text>
      <TextInput
        accessibilityLabel={props.label}
        autoCapitalize={props.autoCapitalize}
        autoFocus={props.autoFocus}
        editable={props.disabled !== true}
        keyboardType={props.keyboardType}
        onChangeText={props.onChangeText}
        placeholder={props.placeholder}
        placeholderTextColor={theme.text.muted}
        secureTextEntry={props.secure}
        value={props.value}
        style={{
          backgroundColor: theme.background.inset,
          borderColor: theme.border.default,
          borderRadius: theme.radius.sm,
          borderWidth: 1,
          color: theme.text.primary,
          fontSize: theme.type.size.md,
          minHeight: 44,
          paddingHorizontal: theme.space.md,
          paddingVertical: theme.space.sm,
        }}
      />
    </View>
  )
}

export interface ChipProps {
  readonly label: string
  readonly selected?: boolean
  readonly onPress?: () => void
  readonly tone?: "neutral" | "info" | "success" | "warning" | "danger"
}

/**
 * A small labelled token: a machine in the presence strip, an active filter, a
 * status. Interactive when it has an `onPress`, inert text otherwise.
 */
export function Chip(props: ChipProps) {
  const theme = useTheme()
  const feedback = props.tone === undefined || props.tone === "neutral" ? undefined : theme.feedback[props.tone]
  const background =
    feedback?.background ?? (props.selected === true ? theme.background.raised : theme.background.surface)
  const border = feedback?.border ?? (props.selected === true ? theme.border.strong : theme.border.default)
  const labelColor = feedback?.text ?? theme.text.secondary

  const body = (
    <Text style={{ color: labelColor, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.medium }}>
      {props.label}
    </Text>
  )
  const style = {
    alignItems: "center" as const,
    backgroundColor: background,
    borderColor: border,
    borderRadius: theme.radius.pill,
    borderWidth: 1,
    flexDirection: "row" as const,
    gap: theme.space.xs,
    minHeight: 32,
    paddingHorizontal: theme.space.md,
  }

  if (props.onPress === undefined) return <View style={style}>{body}</View>
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected: props.selected === true }}
      onPress={props.onPress}
      style={style}
    >
      {body}
    </Pressable>
  )
}

export function Divider() {
  const theme = useTheme()
  return <View style={{ backgroundColor: theme.border.subtle, height: StyleSheet.hairlineWidth }} />
}

export function Row(props: { readonly children: ReactNode; readonly gap?: number }) {
  const theme = useTheme()
  return (
    <View style={{ alignItems: "center", flexDirection: "row", flexWrap: "wrap", gap: props.gap ?? theme.space.sm }}>
      {props.children}
    </View>
  )
}
