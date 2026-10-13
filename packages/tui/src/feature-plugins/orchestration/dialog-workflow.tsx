import type { WorkflowDefinition, WorkflowRun } from "@supercode/client"
import type { Plugin } from "@supercode/plugin/tui"
import { RGBA, type InputRenderable, type ScrollBoxRenderable } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, For, on, onMount, Show } from "solid-js"
import { clock, SEP } from "../../component/progress/format"
import { Locale } from "../../util/locale"
import { rememberedInput, saveWorkflow, startWorkflow } from "./actions"
import { runState, stateTone } from "./panel-model"

type Context = Plugin.Context

/** How many runs the Recent section asks for; the picker is a launcher, not a history browser. */
const RECENT = 12

type Item =
  | { readonly kind: "definition"; readonly definition: WorkflowDefinition }
  | { readonly kind: "run"; readonly run: WorkflowRun }

type Visual =
  | { readonly kind: "header"; readonly title: string; readonly top?: boolean }
  | { readonly kind: "empty"; readonly title: string }
  | { readonly kind: "item"; readonly item: Item }

/** Show the launcher through the dialog host; the plugin owns its content. */
export function openWorkflowLauncher(props: {
  context: Context
  /** Session a picked workflow starts in. */
  sessionID: string
  /** Opens a run's page; the launcher closes itself first. */
  onOpenRun: (sessionID: string, runID: string) => void
}) {
  props.context.ui.dialog.show(() => (
    <WorkflowLauncher context={props.context} sessionID={props.sessionID} onOpenRun={props.onOpenRun} />
  ))
}

/**
 * The workflow picker: definitions with their phases on top, recent runs across
 * sessions below. Enter runs the selected definition (after an input prompt
 * pre-filled from the last run of that workflow) or opens the selected run.
 */
export function WorkflowLauncher(props: {
  context: Context
  sessionID: string
  onOpenRun: (sessionID: string, runID: string) => void
}) {
  const context = props.context
  const theme = () => context.theme
  const dims = useTerminalDimensions()
  const [definitions, setDefinitions] = createSignal<WorkflowDefinition[]>([])
  const [runs, setRuns] = createSignal<WorkflowRun[]>([])
  const [loaded, setLoaded] = createSignal(false)
  const [query, setQuery] = createSignal("")
  const [cursor, setCursor] = createSignal(0)
  let scroll: ScrollBoxRenderable | undefined

  onMount(() => {
    void Promise.all([
      context.client.workflow.definition.list({ sessionID: props.sessionID }).catch(() => []),
      context.client.workflow.recent({ limit: RECENT }).catch(() => []),
    ]).then(([found, recent]) => {
      setDefinitions([...found])
      setRuns([...recent])
      setLoaded(true)
    })
  })

  const filtering = () => query().trim().length > 0
  const matches = (fields: readonly string[]) => {
    const needle = query().trim().toLowerCase()
    return !needle || fields.join(" ").toLowerCase().includes(needle)
  }
  const shownDefinitions = createMemo(() =>
    definitions().filter((definition) =>
      matches([
        definition.name,
        definition.description ?? "",
        definition.source,
        definition.path ?? "",
        ...(definition.phases ?? []).map((phase) => phase.title),
      ]),
    ),
  )
  const shownRuns = createMemo(() =>
    runs().filter((run) => matches([run.workflow, run.input ?? "", run.status, run.sessionID])),
  )
  const visuals = createMemo<Visual[]>(() => {
    const section = (title: string, empty: string, top: boolean, entries: readonly Item[]): Visual[] => {
      if (entries.length === 0 && filtering()) return []
      return [
        { kind: "header" as const, title, top },
        ...(entries.length > 0
          ? entries.map((item): Visual => ({ kind: "item", item }))
          : [{ kind: "empty" as const, title: empty }]),
      ]
    }
    return [
      ...section(
        "workflows",
        "no workflows found",
        false,
        shownDefinitions().map((definition): Item => ({ kind: "definition", definition })),
      ),
      ...section(
        "recent runs",
        "no recent runs yet",
        true,
        shownRuns().map((run): Item => ({ kind: "run", run })),
      ),
    ]
  })
  const items = createMemo(() => visuals().flatMap((visual) => (visual.kind === "item" ? [visual.item] : [])))
  const at = () => Math.max(0, Math.min(items().length - 1, cursor()))
  const selected = (): Item | undefined => items()[at()]
  createEffect(
    on(
      () => query(),
      () => setCursor(0),
    ),
  )
  const move = (delta: number) => setCursor(Math.max(0, Math.min(items().length - 1, at() + delta)))

  const choose = async () => {
    const item = selected()
    if (!item) return
    if (item.kind === "run") {
      context.ui.dialog.clear()
      props.onOpenRun(item.run.sessionID, item.run.id)
      return
    }
    const input = await context.ui.dialog.prompt({
      title: item.definition.name,
      description: item.definition.description,
      placeholder: "What should it do? (optional when a goal is set)",
      value: rememberedInput(context, item.definition.name),
    })
    if (input === undefined) return
    await startWorkflow(context, props.sessionID, item.definition.name, input)
  }
  const savable = () => {
    const item = selected()
    return item?.kind === "run" && item.run.source === "dynamic" && item.run.path !== undefined
  }
  const save = () => {
    const item = selected()
    if (item?.kind !== "run") return
    void saveWorkflow(context, item.run)
  }

  context.keymap.layer(() => ({
    mode: "modal",
    commands: [
      { bind: "up,k", title: "Previous workflow", group: "Workflows", run: () => void move(-1) },
      { bind: "down,j", title: "Next workflow", group: "Workflows", run: () => void move(1) },
      { bind: "return", title: "Run or open", group: "Workflows", run: () => void choose() },
      {
        // Plain letters belong to the filter input while it is focused.
        bind: "alt+s",
        title: "Save workflow script",
        group: "Workflows",
        enabled: savable,
        run: save,
      },
    ],
  }))

  // Keep the cursor visible inside the scrollbox without owning a scroll model.
  const reveal = () => {
    const index = visuals().findIndex(
      (visual) => visual.kind === "item" && visual.item === selected(),
    )
    if (index < 0 || !scroll?.height) return
    const target = scroll.getChildren()[index]
    if (!target) return
    const y = target.y - scroll.y
    if (y >= scroll.height) scroll.scrollBy(y - scroll.height + 1)
    else if (y < 0) scroll.scrollBy(y)
  }
  createEffect(
    on(
      () => at(),
      () => reveal(),
    ),
  )

  const hints = () =>
    [
      "↑↓ move",
      "⏎ run or open",
      savable() ? "alt+s save" : "",
      "esc close",
    ]
      .filter(Boolean)
      .join(SEP)
  const meta = () =>
    loaded() ? `${definitions().length} workflows${SEP}${runs().length} recent` : "loading…"

  return (
    <box flexDirection="column" flexShrink={1} minHeight={0}>
      <box paddingLeft={2} paddingRight={2} flexDirection="row" justifyContent="space-between">
        <text fg={theme().text.muted} wrapMode="none">
          workflows
        </text>
        <text fg={theme().text.muted} wrapMode="none">
          {meta()}
        </text>
      </box>
      <text fg={theme().border.base} wrapMode="none">
        {"─".repeat(dims().width)}
      </text>
      <box paddingLeft={2} paddingRight={2} flexDirection="row" gap={1}>
        <text fg={theme().text.formfield.selected} wrapMode="none">
          ›
        </text>
        <input
          ref={(value: InputRenderable) => {
            setTimeout(() => !value.isDestroyed && value.focus(), 1)
          }}
          onInput={(value: string) => setQuery(value)}
          backgroundColor={RGBA.fromInts(0, 0, 0, 0)}
          focusedBackgroundColor={RGBA.fromInts(0, 0, 0, 0)}
          textColor={theme().text.base}
          focusedTextColor={theme().text.base}
          cursorColor={theme().text.formfield.selected}
          placeholder="filter workflows"
          placeholderColor={theme().text.muted}
          flexGrow={1}
        />
      </box>
      <text fg={theme().border.base} wrapMode="none">
        {"─".repeat(dims().width)}
      </text>
      <scrollbox
        ref={(value: ScrollBoxRenderable) => (scroll = value)}
        scrollbarOptions={{ visible: false }}
        maxHeight={Math.max(3, Math.floor(dims().height * 0.6) - 8)}
        flexShrink={1}
        minHeight={0}
      >
        <For each={visuals()}>
          {(visual) => (
            <LauncherRow
              context={context}
              visual={visual}
              selected={visual.kind === "item" && visual.item === selected()}
              onSelect={() => {
                if (visual.kind !== "item") return
                const index = items().indexOf(visual.item)
                setCursor(index < 0 ? at() : index)
              }}
            />
          )}
        </For>
      </scrollbox>
      <text fg={theme().border.base} wrapMode="none">
        {"─".repeat(dims().width)}
      </text>
      <box paddingLeft={2} paddingRight={2}>
        <text fg={theme().text.muted} wrapMode="none">
          {hints()}
        </text>
      </box>
    </box>
  )
}

function LauncherRow(props: {
  context: Context
  visual: Visual
  selected: boolean
  onSelect: () => void
}) {
  const theme = () => props.context.theme
  if (props.visual.kind === "header")
    return (
      <box paddingLeft={2} paddingTop={props.visual.top ? 1 : 0}>
        <text fg={theme().text.muted} wrapMode="none">
          {props.visual.title}
        </text>
      </box>
    )
  if (props.visual.kind === "empty")
    return (
      <box paddingLeft={4}>
        <text fg={theme().text.muted} wrapMode="none">
          {props.visual.title}
        </text>
      </box>
    )
  if (props.visual.item.kind === "definition")
    return (
      <DefinitionRow
        context={props.context}
        definition={props.visual.item.definition}
        selected={props.selected}
        onSelect={props.onSelect}
      />
    )
  return <RunRow context={props.context} run={props.visual.item.run} selected={props.selected} onSelect={props.onSelect} />
}

function DefinitionRow(props: {
  context: Context
  definition: WorkflowDefinition
  selected: boolean
  onSelect: () => void
}) {
  const theme = () => props.context.theme
  const phases = () => (props.definition.phases ?? []).map((phase) => phase.title).join(SEP)
  const details = () =>
    [phases() ? `phases${SEP}${phases()}` : "", props.definition.path ?? ""].filter(Boolean)
  return (
    <box
      flexDirection="column"
      backgroundColor={props.selected ? theme().background.action.primary.focused : undefined}
      onMouseUp={props.onSelect}
    >
      <box flexDirection="row" gap={2} paddingLeft={2} paddingRight={2}>
        <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
          {"  "}
          <span style={{ fg: props.selected ? theme().text.action.primary.focused : theme().text.base }}>
            {props.definition.name}
          </span>
          <Show when={props.definition.description}>
            <span style={{ fg: theme().text.muted }}>{"  " + props.definition.description}</span>
          </Show>
        </text>
        <text wrapMode="none" flexShrink={0} fg={theme().text.muted}>
          {props.definition.source}
        </text>
      </box>
      <For each={details()}>
        {(line) => (
          <box paddingLeft={4}>
            <text wrapMode="none" truncate fg={theme().text.muted}>
              {Locale.truncateMiddle(line, 100)}
            </text>
          </box>
        )}
      </For>
    </box>
  )
}

function RunRow(props: {
  context: Context
  run: WorkflowRun
  selected: boolean
  onSelect: () => void
}) {
  const theme = () => props.context.theme
  const input = () => props.run.input?.split("\n")[0]?.trim()
  const age = () => clock(Math.max(0, Date.now() - (props.run.time.completed ?? props.run.time.updated)))
  return (
    <box
      flexDirection="row"
      gap={2}
      paddingLeft={2}
      paddingRight={2}
      backgroundColor={props.selected ? theme().background.action.primary.focused : undefined}
      onMouseUp={props.onSelect}
    >
      <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
        {"  "}
        <span style={{ fg: props.selected ? theme().text.action.primary.focused : theme().text.base }}>
          {props.run.workflow}
        </span>
        <Show when={input()}>
          <span style={{ fg: theme().text.muted }}>{"  " + input()}</span>
        </Show>
      </text>
      <text wrapMode="none" flexShrink={0} fg={stateTone(theme(), runState(props.run.status))}>
        {props.run.status}
      </text>
      <text wrapMode="none" flexShrink={0} fg={theme().text.muted}>
        {age()}
        {SEP}
        {props.run.sessionID}
      </text>
    </box>
  )
}
