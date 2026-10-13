import type { WorkflowRun } from "@supercode/client"
import type { Plugin } from "@supercode/plugin/tui"
import { upsertRun } from "../../context/orchestration"
import { errorMessage } from "../../util/error"

type Context = Plugin.Context

/** Last input per workflow name, so a re-run starts from what the user typed before. */
export function rememberedInput(context: Context, workflow: string): string | undefined {
  const [inputs] = workflowInputs(context)
  const value = inputs[workflow]
  return typeof value === "string" && value ? value : undefined
}

function workflowInputs(context: Context) {
  return context.storage.store("workflow.inputs", { initial: {} as Record<string, string> })
}

export async function rememberInput(context: Context, workflow: string, input: string) {
  if (!input.trim()) return
  const [, update] = workflowInputs(context)
  await update((draft) => {
    draft[workflow] = input
  }).catch((error) => console.error("Failed to remember the workflow input", error))
}

/** Start a named workflow (or a dynamic run's script by path) and record the input for reuse. */
export async function startWorkflow(
  context: Context,
  sessionID: string,
  workflow: string,
  input: string,
  path?: string,
) {
  const run = await context.client.workflow
    .start({ sessionID, workflow, ...(input ? { input } : {}), ...(path ? { path } : {}) })
    .catch((error: unknown) => {
      context.ui.toast.show({ message: errorMessage(error), variant: "error" })
      return undefined
    })
  if (!run) return undefined
  upsertRun(run)
  context.ui.toast.show({ message: `Started workflow ${run.workflow}`, variant: "info" })
  await rememberInput(context, workflow, input)
  return run
}

/** The one save flow: name the script, pick a scope, write it into the workflows directory. */
export async function saveWorkflow(context: Context, run: WorkflowRun) {
  if (!run.path) {
    context.ui.toast.show({ message: "This run has no script to save", variant: "error" })
    return undefined
  }
  const name = await context.ui.dialog.prompt({ title: "Save workflow", placeholder: run.workflow })
  if (!name) return undefined
  const scope = await context.ui.dialog.select({
    title: `Save ${name} where?`,
    options: [
      { title: "Project", value: "project", description: ".supercode/workflows in this repository" },
      { title: "Global", value: "global", description: "every project on this machine" },
    ],
  })
  if (!scope) return undefined
  return context.client.workflow
    .save({ runID: run.id, name, scope: scope as "project" | "global" })
    .then((definition) => {
      context.ui.toast.show({ message: `Saved ${definition.name}`, variant: "info" })
      return definition
    })
    .catch((error: unknown) => {
      context.ui.toast.show({ message: errorMessage(error), variant: "error" })
      return undefined
    })
}
