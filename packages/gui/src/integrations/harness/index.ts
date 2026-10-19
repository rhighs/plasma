export { startHarnessBridge, killAllChildren } from "./core/child"
export {
  harnessLoginArgs,
  isHarnessAuthError,
  latestTurnNeedsHarnessLogin,
  loginHarness,
  supportsHarnessLogin,
} from "./core/auth"
export {
  applyHarnessEvent,
  applyHarnessEvents,
  appendUser,
  appendSteerUser,
  promoteLastAssistantToPlan,
  stopStreaming,
} from "./core/apply"
export {
  generateCommitMessage,
  generatePrContent,
  pickTextHarness,
  warmupText,
} from "./core/textHarness"
export { registerBuiltinHarnesses } from "./core/register"
export {
  getHarnessAvailabilitySnapshot,
  hasProbedHarnessAvailability,
  harnessUnavailableHint,
  isHarnessAvailable,
  probeHarnessAvailability,
  subscribeHarnessAvailability,
} from "./core/availability"
export {
  getHarness,
  requireHarness,
  isLiveHarness,
  sendHarnessTurn,
  compactHarnessContext,
  canCompactHarnessContext,
  steerHarnessTurn,
  canSteerHarness,
  canRewindHarnessLastTurn,
  rewindHarnessLastTurn,
  canForkHarnessSession,
  nativeHistoryApi,
  forkHarnessSession,
  cancelHarnessTurn,
  respondHarnessApproval,
  respondHarnessQuestion,
  keepHarnessQuestionOpen,
  stopHarnessSession,
  configureHarnessIdlePark,
  enforceHarnessIdleLimit,
  forgetHarnessSession,
  bindHarnessSession,
  refreshHarnessCatalogs,
  generateHarnessTitle,
  generateHarnessCommitMessage,
  generateHarnessPrContent,
  generateHarnessBranchName,
  canRunHarnessTextPrompt,
  runHarnessTextPrompt,
  stopHarnessTextPrompts,
} from "./core/registry"
export type {
  ApprovalDecision,
  CompactContextInput,
  HarnessEvent,
  SteerTurnInput,
} from "./core/types"
export { TurnNotReadyError } from "./core/types"
export type {
  UserQuestion,
  UserQuestionPrompt,
  UserQuestionReply,
} from "../../features/sessions/model/userQuestion"
export type { HarnessAdapter, TextPromptInput } from "./core/registry"
