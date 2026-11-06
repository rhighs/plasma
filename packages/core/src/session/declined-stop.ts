export * as SessionDeclinedStop from "./declined-stop.js"

// A permission or question decline stops the turn by self-interrupting the execution fiber, which
// carries no interrupt reason. The step marks the Session here so settlement records a user stop
// (releasing the execution claim) instead of a shutdown that restart recovery would resume.
const marked = new Set<string>()

export function mark(sessionID: string) {
  marked.add(sessionID)
}

export function take(sessionID: string) {
  return marked.delete(sessionID)
}
