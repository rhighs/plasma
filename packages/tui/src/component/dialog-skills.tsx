import type { SkillListEntry } from "@supercode/client"
import { TextAttributes } from "@opentui/core"
import { useRenderer, useTerminalDimensions } from "@opentui/solid"
import path from "node:path"
import { Show, Switch, Match, createMemo, createResource, createSignal } from "solid-js"
import { copyNotice, useClipboard } from "../context/clipboard"
import { useData } from "../context/data"
import { useLocation } from "../context/location"
import { useTuiPaths } from "../context/runtime"
import { useTheme } from "../context/theme"
import { openInEditor } from "../editor"
import { DialogSelect, type DialogSelectOption } from "../ui/dialog-select"
import { useDialog } from "../ui/dialog"
import { sheetGutter } from "../ui/layout"
import { useToast } from "../ui/toast"
import { errorMessage } from "../util/error"
import { abbreviateHome } from "../util/path-format"

/**
 * The skills manager: every installed skill with its scope, path and usage, plus the
 * non-destructive actions — open in the configured editor, copy the path.
 */
export function DialogSkills() {
  const dialog = useDialog()
  const data = useData()
  const location = useLocation()
  const paths = useTuiPaths()
  const theme = useTheme()
  const toast = useToast()
  const clipboard = useClipboard()
  const renderer = useRenderer()
  const dimensions = useTerminalDimensions()
  const gutter = createMemo(() => sheetGutter(dimensions().width))
  dialog.setSize("large")

  const [loadError, setLoadError] = createSignal<unknown>()

  const [skills] = createResource(() =>
    Promise.resolve()
      .then(async () => {
        // Scope labels need the location's project directory, so make sure the info is
        // there even when the dialog opens before the location has settled.
        if (!data.location.info(location.ref)) await data.location.syncInfo(location.ref)
        const current = data.location.skill.list(location.ref)
        if (current) return current
        await data.location.skill.sync(location.ref)
        return data.location.skill.list(location.ref) ?? []
      })
      // Catch so the rejected resource never reaches the memo below: reading
      // skills() in an errored state re-throws and tears down the dialog.
      .catch((error) => {
        setLoadError(error)
        return undefined
      }),
  )

  const showError = createMemo(() => Boolean(loadError()))
  const project = createMemo(() => {
    const info = data.location.info(location.ref)
    return info?.project.canonical ?? info?.project.directory ?? info?.directory
  })

  function open(skill: SkillListEntry) {
    void openInEditor({ path: skill.path, renderer, cwd: path.dirname(skill.path) })
      .then((opened) => {
        if (opened) return
        toast.show({ variant: "warning", message: "No editor configured. Set $VISUAL or $EDITOR to open a skill." })
      })
      .catch(toast.error)
  }

  const options = createMemo<DialogSelectOption<string>[]>(() => {
    if (showError()) return []
    return (skills() ?? [])
      .toSorted((a, b) => a.name.localeCompare(b.name))
      .map((skill) => {
        const where = scope(project(), paths.home, skill.path)
        return {
          title: skill.name,
          value: skill.id,
          searchText: [skill.id, skill.description, where].filter(Boolean).join(" "),
          description: skill.description?.replace(/\s+/g, " ").trim(),
          footer: usageLabel(skill.usage),
          details: [
            where ? `${where} · ${abbreviateHome(skill.path, paths.home)}` : abbreviateHome(skill.path, paths.home),
          ],
          onSelect: () => open(skill),
        }
      })
  })

  return (
    <DialogSelect
      title="Skills"
      options={options()}
      renderFilter={!showError() && !skills.loading}
      locked={showError() || skills.loading}
      actions={[
        {
          command: "dialog.skills.copy",
          title: "copy path",
          onTrigger: (option) => {
            const skill = (skills() ?? []).find((item) => item.id === option.value)
            if (!skill) return
            void clipboard
              .write(skill.path)
              .then((result) => toast.show(copyNotice(result)))
              .catch(toast.error)
          },
        },
      ]}
      footer={
        <Show
          when={process.env.VISUAL || process.env.EDITOR}
          fallback={<text fg={theme.text.muted}>set $VISUAL or $EDITOR to open a skill</text>}
        >
          <text fg={theme.text.muted}>enter opens the skill file</text>
        </Show>
      }
      emptyView={
        <Switch
          fallback={
            <box paddingLeft={gutter()} paddingRight={gutter()}>
              <text fg={theme.text.muted}>No skills installed</text>
            </box>
          }
        >
          <Match when={showError()}>
            <box paddingLeft={gutter()} paddingRight={gutter()}>
              <text fg={theme.text.feedback.error.base} attributes={TextAttributes.BOLD}>
                Could not load skills
              </text>
              <text fg={theme.text.muted}>{errorMessage(loadError())}</text>
              <text fg={theme.text.muted}>Close and reopen Skills to try again.</text>
            </box>
          </Match>
          <Match when={skills.loading}>
            <box paddingLeft={gutter()} paddingRight={gutter()}>
              <text fg={theme.text.muted}>Loading skills…</text>
            </box>
          </Match>
        </Switch>
      }
      noMatchView={
        <box paddingLeft={gutter()} paddingRight={gutter()}>
          <text fg={theme.text.muted}>No skills match the search</text>
        </box>
      }
    />
  )
}

/**
 * The scope discovery distinguished for this skill, when the path proves one:
 * a Claude Code plugin install, the project, or home (global). A skill whose path
 * proves none (for example an absolute path in `skills.paths`) shows its path only.
 */
function scope(project: string | undefined, home: string, file: string) {
  if (project && within(project, file)) return "project"
  if (within(path.join(home, ".claude", "plugins"), file)) return "plugin"
  if (within(home, file)) return "global"
  return undefined
}

function within(parent: string, child: string) {
  const relative = path.relative(parent, child)
  return relative === "" || (!relative.startsWith("..") && !path.isAbsolute(relative))
}

function usageLabel(usage: SkillListEntry["usage"]) {
  if (!usage.loads || usage.lastUsedAt === undefined) return "never used"
  const loads = `${usage.loads} load${usage.loads === 1 ? "" : "s"}`
  const used = `used ${relativeTime(usage.lastUsedAt)}`
  return usage.lastCaller ? `${loads} · ${used} · via ${usage.lastCaller}` : `${loads} · ${used}`
}

function relativeTime(timestamp: number) {
  const seconds = Math.floor((Date.now() - timestamp) / 1000)
  const minutes = Math.floor(seconds / 60)
  const hours = Math.floor(minutes / 60)
  const days = Math.floor(hours / 24)
  if (seconds < 60) return "just now"
  if (minutes < 60) return `${minutes}m ago`
  if (hours < 24) return `${hours}h ago`
  if (days < 7) return `${days}d ago`
  return new Date(timestamp).toLocaleDateString()
}
