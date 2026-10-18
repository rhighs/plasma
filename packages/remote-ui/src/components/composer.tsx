import { useState } from "react"
import { Pressable, Text, TextInput, View } from "react-native"
import type { SessionInbox } from "@supercode/schema/session-inbox"
import { useTheme, type Theme } from "../theme/index.js"
import { Divider } from "./primitives.js"

/**
 * The composer: the control a session is driven from.
 *
 * The reference's composer is one autosizing field with a toolbar under it, and
 * two decisions matter more than the rest of it. The first is that while the
 * agent runs the field stays editable and sending still sends — the prompt
 * waits in a queue card docked above the field, with per-row Steer / Edit /
 * Delete, and only an empty draft turns the primary control into Stop. The
 * second is that the composer offers only what the transport can do: a mode
 * token, an attachment affordance and a permission picker stay hidden until the
 * machine advertises them, because refusing a command outright beats
 * half-supporting it (the reference's own rule for a remote folder).
 *
 * The delivery vocabulary is the repository's, not this file's: `steer` and
 * `queue` are `SessionInbox.Delivery`, so a prompt sent while the agent runs is
 * the durable queue item the inbox API already admits, and Steer is the move
 * that API makes when it changes an item's delivery.
 *
 * Two desktop affordances do not cross. Enter-to-send is left to a web shell:
 * on a phone keyboard the return key belongs to the newline, and the composer
 * submits from the primary control, which sits in the bottom right corner where
 * a thumb already is. The mirrored highlight layer behind the textarea — the
 * part of the reference that colours a leading command, skills and mentions as
 * you type — has no React Native equivalent; the leading mode is instead shown
 * as the selected toolbar chip, whose tap is also what removes it.
 *
 * Everything here that a caller can decide without a renderer is a plain
 * function above the component and is tested directly.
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

export type RefusalReason = "empty" | "offline" | "read-only"

/** What the primary control is, right now, for the draft on screen. */
export type ComposerAction =
  | { readonly kind: "send"; readonly text: string; readonly delivery: SessionInbox.Delivery }
  | { readonly kind: "queue"; readonly text: string; readonly delivery: SessionInbox.Delivery }
  | { readonly kind: "stop" }
  | { readonly kind: "refused"; readonly reason: RefusalReason }

/**
 * What pressing the primary control does.
 *
 * The rule is the reference's: while the agent runs the control keeps sending —
 * a draft waits in the queue rather than becoming a Stop — and only an empty
 * draft turns it into Stop. An idle draft sends, using the product's default
 * delivery (`steer`; an idle session delivers it at once).
 *
 * A state that cannot act refuses instead of pretending: a read-only session
 * and a machine the app cannot reach both refuse and keep the draft. Refusing
 * is decided from what the caller knows, never guessed from a failed request.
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
  if (action.reason === "offline") return "Offline · your draft is kept and Send returns with the machine"
  if (action.reason === "read-only") return "Read only · this client may not send to this session"
  return undefined
}

/** One queued row's status, in the reference's own words. */
export function queuedLabel(item: QueuedPrompt): string {
  if (item.status === "failed") return `Not sent · ${item.reason ?? "the machine did not accept it"}`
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

/**
 * The mode a draft leads with, when the machine advertises it. A token the
 * machine does not know is not a mode: it stays plain text and the toolbar
 * does not light up for a command the machine would refuse.
 */
export function modeOf(value: string, modes: ReadonlyArray<ComposerMode>): ComposerMode | undefined {
  const name = leadToken(value)?.slice(1)
  if (name === undefined) return undefined
  return modes.find((mode) => mode === name)
}

export function modeLabel(mode: ComposerMode): string {
  return mode === "plan" ? "Plan" : "Draft"
}

/**
 * Set or clear the draft's leading mode token.
 *
 * The token lives in the draft because that is where the machine reads it; the
 * chip is the same state, so tapping the selected chip removes the token — the
 * reference's removable pill, expressed as one control instead of two. A mode
 * the machine does not advertise is never written.
 */
export function setMode(value: string, mode: ComposerMode | undefined, modes: ReadonlyArray<ComposerMode>): string {
  if (mode !== undefined && !modes.includes(mode)) return value
  const body = modeOf(value, modes) === undefined ? value : value.replace(/^\/[a-z][a-z0-9-]*\s*/i, "")
  if (mode === undefined) return body
  return body === "" ? `/${mode} ` : `/${mode} ${body}`
}

/**
 * The field's placeholder. It promises only what the transport offers: a bare
 * remote prompt never mentions `@` references or commands the machine refuses.
 */
export function composerPlaceholder(capabilities: ComposerCapabilities): string {
  if (capabilities.modes.length === 0) return "Ask the agent to build something…"
  return `Ask the agent, or start with ${capabilities.modes.map((mode) => `/${mode}`).join(" or ")}…`
}

/**
 * The one permission a remote client may show but never choose: the research is
 * explicit that a phone mirrors the machine's mode, lowers it, and never raises
 * a session into a bypass. A machine already in a bypass keeps the chip, inert.
 */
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

/** The height at which the field stops growing and scrolls (the reference's 160). */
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

  // Edit pulls the message back into the box — the reference's `x` on a queued
  // row — and reports it so the screen can drop the row it took the text from.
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

/**
 * The queue, docked directly above the field: one row per message, each with
 * the text, its own delivery status, and the three per-message actions the
 * reference exposes — Steer (inject into the running turn), Edit (pull the text
 * back into the box) and Delete — rather than a hidden default.
 */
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

/**
 * The primary control: send, queue or stop, at 44 points square and in the
 * bottom right corner where a thumb rests. Colour follows the role — the
 * interactive accent for a send, the strongest action for Stop, the disabled
 * pair when the control cannot act.
 */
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

/**
 * The composer's own chrome — a toolbar chip, a queue action, a permission
 * choice. Interactive when it has an `onPress`, inert text otherwise, and 44
 * points tall either way so nothing in the composer needs a second tap to hit.
 */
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
