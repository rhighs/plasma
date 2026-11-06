export * as TaskProgress from "./progress.js"

import { SessionEvent } from "@plasma/schema/session-event"

// Every event that means the child Session moved. Retries are handled separately because a provider wait is not
// progress, and a plain backoff does not fabricate one.
export const events = [
  SessionEvent.Execution.Started,
  SessionEvent.Execution.Succeeded,
  SessionEvent.Execution.Failed,
  SessionEvent.Execution.Interrupted,
  SessionEvent.Step.Started,
  SessionEvent.Step.Streamed,
  SessionEvent.Step.Ended,
  SessionEvent.Step.Failed,
  SessionEvent.Text.Started,
  SessionEvent.Text.Delta,
  SessionEvent.Text.Ended,
  SessionEvent.Reasoning.Started,
  SessionEvent.Reasoning.Delta,
  SessionEvent.Reasoning.Ended,
  SessionEvent.Tool.Input.Started,
  SessionEvent.Tool.Input.Ended,
  SessionEvent.Tool.Called,
  SessionEvent.Tool.Progress,
  SessionEvent.Tool.Success,
  SessionEvent.Tool.Failed,
  SessionEvent.Shell.Started,
  SessionEvent.Shell.Ended,
  SessionEvent.UsageUpdated,
] as const
