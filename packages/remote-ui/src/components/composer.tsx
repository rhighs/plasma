import { useState } from "react"
import { Pressable, Text, TextInput, View } from "react-native"
import type { SessionInbox } from "@supercode/schema/session-inbox"
import { useTheme, type Theme } from "../theme/index.js"
import { Divider } from "./primitives.js"

/**
 * The control a session is driven from. While the agent runs, sending queues the
 * prompt; only an empty draft turns the primary control into Stop. Mode, attach
 * and access controls appear only when the machine advertises them.
 *
 * Enter does not send: on a phone the return key inserts a newline, and the
 * primary control submits. The leading mode is shown as a selected toolbar chip,
 * since there is no highlight layer behind the field on React Native.
 */

/** One queued prompt: the same durable `session_inbox` row the inbox API admits. */
export interface QueuedPrompt {
  /** The inbox item id, which the machine reconciles a retry against. */
  readonly id: string
  readonly text: string
  readonly delivery: SessionInbox.Delivery
  readonly status?: "waiting" | "sending" | "failed"
  /** Why a failed row failed: the row says so rather than disappearing. */
  readonly reason?: string
}

/** A leading-token mode the toolbar can offer. One is on at a time. */
export type ComposerMode = "plan" | "draft"

/** What a row of the queue card asks for. */
export type QueueAction = "steer" | "edit" | "delete" | "retry"

/** One permission choice; the machine's own set, never one this client invents. */
export interface AccessOption {
  readonly id: string
  readonly label: string
}

/**
 * What a transport can do beyond a plain prompt. A machine that has not
 * advertised anything gets a field, a send control and nothing else.
 */
export interface ComposerCapabilities {
  readonly modes: ReadonlyArray<ComposerMode>
  readonly attachments: boolean
  readonly access: boolean
}

/** The composer before a machine has advertised anything: a prompt and a send control. */
export const noCapabilities: ComposerCapabilities = { modes: [], attachments: false, access: false }

export function resolveCapabilities(capabilities: Partial<ComposerCapabilities> | undefined): ComposerCapabilities {
  if (capabilities === undefined) return noCapabilities
  return {
    modes: capabilities.modes ?? [],
    attachments: capabilities.attachments ?? false,
    access: capabilities.access ?? false,
  }
}

export interface ComposerState {
  readonly value: string
  readonly busy: boolean
  readonly connected: boolean
  readonly readOnly: boolean
}

type RefusalReason = "empty" | "offline" | "read-only"

/** What the primary control is, right now, for the draft on screen. */
export type ComposerAction =
  | { readonly kind: "send"; readonly text: string; readonly delivery: SessionInbox.Delivery }
  | { readonly kind: "queue"; readonly text: string; readonly delivery: SessionInbox.Delivery }
  | { readonly kind: "stop" }
  | { readonly kind: "refused"; readonly reason: RefusalReason }

/**
 * What pressing the primary control does. While the agent runs, a draft queues
 * rather than stopping; an idle draft sends with `steer` (delivered at once when
 * idle). A read-only session or an unreachable machine refuses and keeps the draft.
 */
export function composerAction(state: ComposerState): ComposerAction {
  if (state.readOnly) return { kind: "refused", reason: "read-only" }
  if (!state.connected) return { kind: "refused", reason: "offline" }
  if (state.value.trim() === "") return state.busy ? { kind: "stop" } : { kind: "refused", reason: "empty" }
  if (state.busy) return { kind: "queue", text: state.value, delivery: "queue" }
  return { kind: "send", text: state.value, delivery: "steer" }
}

/** The draft after the control is pressed: a submission clears it, a stop and a refusal keep it. */
export function draftAfter(action: ComposerAction, value: string): string {
  if (action.kind === "send" || action.kind === "queue") return ""
  return value
}

/** The control's accessibility label: it promises exactly what its tap does. */
export function composerActionLabel(action: ComposerAction): string {
  if (action.kind === "send") return "Send"
  if (action.kind === "queue") return "Queue message"
  if (action.kind === "stop") return "Stop"
  if (action.reason === "offline") return "Offline"
  if (action.reason === "read-only") return "Read only"
  return "Send"
}

/** Why the control is unavailable, or undefined when it is available or merely idle. */
export function composerRefusalNote(action: ComposerAction): string | undefined {
  if (action.kind !== "refused") return undefined
  if (action.reason === "offline") return "Offline. Your draft is kept until the machine reconnects."
  if (action.reason === "read-only") return "Read only. This client cannot send to this session."
  return undefined
}

/** One queued row's status. */
export function queuedLabel(item: QueuedPrompt): string {
  if (item.status === "failed") return `Not sent: ${item.reason ?? "the machine did not accept it"}`
  if (item.status === "sending") return "Sending…"
  if (item.delivery === "steer") return "Steering"
  return "Waiting to send"
}

/** The queue's paused banner. An interrupt pauses the queue rather than dropping it. */
export const queuePausedNote = "Queue paused because you interrupted"

/** The command token at the head of a draft: `/plan` in `/plan ship it`. */
export function leadToken(value: string): string | undefined {
  const match = /^\/([a-z][a-z0-9-]*)/i.exec(value)
  if (match === null) return undefined
  return `/${match[1].toLowerCase()}`
}

/** The mode a draft leads with, when the machine advertises it; unknown tokens stay plain text. */
export function modeOf(value: string, modes: ReadonlyArray<ComposerMode>): ComposerMode | undefined {
  const name = leadToken(value)?.slice(1)
  if (name === undefined) return undefined
  return modes.find((mode) => mode === name)
}

export function modeLabel(mode: ComposerMode): string {
  return mode === "plan" ? "Plan" : "Draft"
}

/** Sets or clears the draft's leading mode token. Tapping the selected chip clears it. */
export function setMode(value: string, mode: ComposerMode | undefined, modes: ReadonlyArray<ComposerMode>): string {
  if (mode !== undefined && !modes.includes(mode)) return value
  const body = modeOf(value, modes) === undefined ? value : value.replace(/^\/[a-z][a-z0-9-]*\s*/i, "")
  if (mode === undefined) return body
  return body === "" ? `/${mode} ` : `/${mode} ${body}`
}

/** The placeholder names only the modes the machine offers. */
export function composerPlaceholder(capabilities: ComposerCapabilities): string {
  if (capabilities.modes.length === 0) return "Ask the agent to build something…"
  return `Ask the agent, or start with ${capabilities.modes.map((mode) => `/${mode}`).join(" or ")}…`
}

/** A remote client may lower a session's access mode but never raise it to bypass. */
export const bypassAccessID = "bypass"

/** The permission choices a remote client may offer. */
export function offerableAccess(options: ReadonlyArray<AccessOption>): ReadonlyArray<AccessOption> {
  return options.filter((option) => option.id !== bypassAccessID)
}

export interface ComposerProps {
  /** The draft. The screen owns it so the transcript re-rendering cannot eat it. */
  readonly value: string
  readonly onChangeText: (value: string) => void
  /**
   * Send the draft. The delivery is the product's own vocabulary: `steer` for a
   * fresh prompt (the default), `queue` when the agent is already running.
   */
  readonly onSubmit: (text: string, delivery: SessionInbox.Delivery) => void
  /** The agent is running: sending queues, and an empty draft stops instead. */
  readonly busy?: boolean
  /** The machine can be reached. Absent means it can. */
  readonly connected?: boolean
  /** The transport refuses to act on this session; the draft stays readable. */
  readonly readOnly?: boolean
  readonly queue?: ReadonlyArray<QueuedPrompt>
  readonly queuePaused?: boolean
  readonly onQueueAction?: (id: string, action: QueueAction) => void
  /** Take a paused queue back up: what the paused banner's Resume calls. */
  readonly onResumeQueue?: () => void
  /** Interrupt the run: what the control does with an empty draft while the agent runs. */
  readonly onStop?: () => void
  readonly capabilities?: Partial<ComposerCapabilities>
  /** The permission mode the machine is in, and the ones it will accept. */
  readonly access?: { readonly value: string; readonly options: ReadonlyArray<AccessOption> }
  readonly onAccessChange?: (id: string) => void
  readonly onAttach?: () => void
  /** The last turn was recalled for editing; the composer offers a way out of it. */
  readonly editing?: boolean
  readonly onCancelEdit?: () => void
  /** `hero` is the centred empty-session form; `docked` sits under a transcript. */
  readonly variant?: "docked" | "hero"
  readonly autoFocus?: boolean
  readonly placeholder?: string
}

/** The height at which the field stops growing and scrolls. */
const fieldLimit = 160

export function Composer(props: ComposerProps) {
  const theme = useTheme()
  const capabilities = resolveCapabilities(props.capabilities)
  const action = composerAction({
    value: props.value,
    busy: props.busy === true,
    connected: props.connected !== false,
    readOnly: props.readOnly === true,
  })
  const queue = props.queue ?? []
  const fieldPadding = props.variant === "hero" ? theme.space.lg : theme.space.md
  const lineHeight = theme.type.size.lg * theme.type.lineHeight.normal
  const textFloor = Math.round(lineHeight)
  const textLimit = fieldLimit - fieldPadding * 2
  const [textHeight, setTextHeight] = useState(textFloor)
  const refusal = composerRefusalNote(action)
  const access = props.access
  const activeMode = modeOf(props.value, capabilities.modes)
  const currentAccess = access === undefined ? undefined : access.options.find((option) => option.id === access.value)

  const press = () => {
    if (action.kind === "refused") return
    if (action.kind === "stop") {
      if (props.onStop !== undefined) props.onStop()
      return
    }
    props.onSubmit(action.text, action.delivery)
    props.onChangeText(draftAfter(action, props.value))
  }

  // Edit pulls the text back into the box and reports it so the screen drops the row.
  const queueAction = (item: QueuedPrompt, intent: QueueAction) => {
    if (intent === "edit") props.onChangeText(item.text)
    props.onQueueAction?.(item.id, intent)
  }

  return (
    <View style={{ gap: theme.space.sm }}>
      {queue.length === 0 ? null : (
        <QueueCard
          queue={queue}
          paused={props.queuePaused === true}
          onAction={queueAction}
          onResume={props.onResumeQueue}
        />
      )}
      <View
        style={{
          backgroundColor: theme.background.inset,
          borderColor: theme.border.default,
          borderRadius: theme.radius.md,
          borderWidth: 1,
          gap: theme.space.sm,
          padding: fieldPadding,
        }}
      >
        {props.editing === true ? (
          <View
            style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm, justifyContent: "space-between" }}
          >
            <Text style={{ color: theme.text.secondary, flex: 1, fontSize: theme.type.size.sm }}>
              Editing your last prompt
            </Text>
            {props.onCancelEdit === undefined ? null : (
              <ComposerControl label="Cancel edit" onPress={props.onCancelEdit} tone="secondary" />
            )}
          </View>
        ) : null}

        <TextInput
          accessibilityLabel="Prompt"
          autoFocus={props.autoFocus === true}
          editable={props.readOnly !== true}
          multiline
          onChangeText={props.onChangeText}
          onContentSizeChange={(event) =>
            setTextHeight(Math.min(Math.max(Math.round(event.nativeEvent.contentSize.height), textFloor), textLimit))
          }
          placeholder={props.placeholder ?? composerPlaceholder(capabilities)}
          placeholderTextColor={theme.text.muted}
          textAlignVertical="top"
          value={props.value}
          style={{
            color: theme.text.primary,
            fontSize: theme.type.size.lg,
            height: textHeight,
            lineHeight,
            padding: 0,
          }}
        />

        {refusal === undefined ? null : (
          <Text
            style={{
              color:
                action.kind === "refused" && action.reason === "offline"
                  ? theme.feedback.warning.text
                  : theme.text.muted,
              fontSize: theme.type.size.xs,
            }}
          >
            {refusal}
          </Text>
        )}

        <View style={{ alignItems: "flex-end", flexDirection: "row", gap: theme.space.sm }}>
          <View style={{ flex: 1, flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            {capabilities.attachments && props.onAttach !== undefined ? (
              <ComposerControl label="Attach" onPress={props.onAttach} />
            ) : null}
            {capabilities.modes.map((mode) => (
              <ComposerControl
                key={mode}
                accessibilityLabel={activeMode === mode ? `Remove ${modeLabel(mode)} mode` : `${modeLabel(mode)} mode`}
                label={modeLabel(mode)}
                onPress={() =>
                  props.onChangeText(setMode(props.value, activeMode === mode ? undefined : mode, capabilities.modes))
                }
                selected={activeMode === mode}
              />
            ))}
            {capabilities.access && access !== undefined ? (
              <>
                {offerableAccess(access.options).map((option) => (
                  <ComposerControl
                    key={option.id}
                    label={option.label}
                    onPress={() => props.onAccessChange?.(option.id)}
                    selected={access.value === option.id}
                  />
                ))}
                {currentAccess !== undefined && currentAccess.id === bypassAccessID ? (
                  <ComposerControl label={currentAccess.label} selected />
                ) : null}
              </>
            ) : null}
          </View>
          <PrimaryControl action={action} onPress={press} />
        </View>
      </View>
    </View>
  )
}

/** The queue, docked above the field: one row per message with its status and Steer, Edit, Delete. */
function QueueCard(props: {
  readonly queue: ReadonlyArray<QueuedPrompt>
  readonly paused: boolean
  readonly onAction: (item: QueuedPrompt, action: QueueAction) => void
  readonly onResume?: () => void
}) {
  const theme = useTheme()
  return (
    <View
      style={{
        backgroundColor: theme.background.raised,
        borderColor: theme.border.default,
        borderRadius: theme.radius.lg,
        borderWidth: 1,
        overflow: "hidden",
      }}
    >
      {props.paused ? (
        <View
          style={{
            alignItems: "center",
            backgroundColor: theme.feedback.info.background,
            flexDirection: "row",
            gap: theme.space.sm,
            justifyContent: "space-between",
            paddingHorizontal: theme.space.md,
            paddingVertical: theme.space.sm,
          }}
        >
          <Text style={{ color: theme.feedback.info.text, flex: 1, fontSize: theme.type.size.sm }}>
            {queuePausedNote}
          </Text>
          {props.onResume === undefined ? null : (
            <ComposerControl label="Resume" onPress={props.onResume} tone="secondary" />
          )}
        </View>
      ) : null}
      {props.queue.map((item, index) => (
        <View key={item.id}>
          {index === 0 && !props.paused ? null : <Divider />}
          <View style={{ gap: theme.space.sm, padding: theme.space.md }}>
            <Text
              numberOfLines={4}
              style={{
                color: theme.text.primary,
                fontSize: theme.type.size.lg,
                lineHeight: theme.type.size.lg * theme.type.lineHeight.normal,
              }}
            >
              {item.text}
            </Text>
            <Text style={{ color: queuedTone(theme, item), fontSize: theme.type.size.xs }}>{queuedLabel(item)}</Text>
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              {item.status === "failed" ? (
                <ComposerControl label="Retry" onPress={() => props.onAction(item, "retry")} tone="primary" />
              ) : (
                <ComposerControl label="Steer" onPress={() => props.onAction(item, "steer")} tone="primary" />
              )}
              <ComposerControl label="Edit" onPress={() => props.onAction(item, "edit")} tone="secondary" />
              <ComposerControl label="Delete" onPress={() => props.onAction(item, "delete")} tone="secondary" />
            </View>
          </View>
        </View>
      ))}
    </View>
  )
}

/** A queued row's status colour: waiting, in flight, or refused by the machine. */
function queuedTone(theme: Theme, item: QueuedPrompt): string {
  if (item.status === "failed") return theme.feedback.danger.text
  if (item.status === "sending") return theme.status.working
  return theme.status.draft
}

/** The primary control: send, queue or stop, 44 points square. */
function PrimaryControl(props: { readonly action: ComposerAction; readonly onPress: () => void }) {
  const theme = useTheme()
  const refused = props.action.kind === "refused"
  const stop = props.action.kind === "stop"
  return (
    <Pressable
      accessibilityLabel={composerActionLabel(props.action)}
      accessibilityRole="button"
      accessibilityState={{ disabled: refused }}
      disabled={refused}
      onPress={props.onPress}
      style={({ pressed }) => ({
        alignItems: "center",
        backgroundColor: stop
          ? theme.action.primary
          : refused
            ? theme.action.disabled
            : pressed
              ? theme.accent.pressed
              : theme.accent.color,
        borderRadius: theme.radius.sm,
        height: 44,
        justifyContent: "center",
        width: 44,
      })}
    >
      {stop ? (
        <View
          style={{ backgroundColor: theme.action.primaryText, borderRadius: theme.radius.xs, height: 12, width: 12 }}
        />
      ) : (
        <Text
          style={{
            color: refused ? theme.action.disabledText : theme.accent.text,
            fontSize: theme.type.size.xl,
            fontWeight: theme.type.weight.semibold,
          }}
        >
          ↑
        </Text>
      )}
    </Pressable>
  )
}

/** Toolbar chip, queue action or permission choice; 44 points tall so every target is one tap. */
function ComposerControl(props: {
  readonly label: string
  readonly onPress?: () => void
  readonly tone?: "primary" | "secondary" | "chip"
  readonly selected?: boolean
  readonly accessibilityLabel?: string
}) {
  const theme = useTheme()
  const tone = props.tone ?? "chip"
  const selected = props.selected === true
  const background =
    tone === "primary"
      ? theme.action.primary
      : tone === "secondary"
        ? theme.action.secondary
        : selected
          ? theme.selection.strong
          : "transparent"
  const color =
    tone === "primary"
      ? theme.action.primaryText
      : tone === "secondary"
        ? theme.action.secondaryText
        : selected
          ? theme.text.primary
          : theme.text.secondary

  const body = (
    <Text numberOfLines={1} style={{ color, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.medium }}>
      {props.label}
    </Text>
  )
  const style = {
    alignItems: "center" as const,
    backgroundColor: background,
    borderColor: tone === "chip" ? (selected ? theme.border.strong : theme.border.default) : "transparent",
    borderRadius: theme.radius.sm,
    borderWidth: 1,
    flexDirection: "row" as const,
    justifyContent: "center" as const,
    minHeight: 44,
    paddingHorizontal: theme.space.md,
  }

  if (props.onPress === undefined) return <View style={style}>{body}</View>
  return (
    <Pressable
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      accessibilityRole="button"
      accessibilityState={{ selected }}
      onPress={props.onPress}
      style={({ pressed }) => ({ ...style, opacity: pressed ? 0.85 : 1 })}
    >
      {body}
    </Pressable>
  )
}
