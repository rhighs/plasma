/**
 * Composer drafts keyed by session id. Lives outside the React tree, so a draft
 * survives closing and reopening the pane but not an app restart or full reload.
 */
import type { ServerSkill } from "../../skills/model/skills"

const drafts = new Map<string, string>()
const skillSelections = new Map<string, ServerSkill[]>()

export function getComposerDraft(sessionId: string): string | undefined {
  return drafts.get(sessionId)
}

export function setComposerDraft(sessionId: string, text: string): void {
  if (text) {
    drafts.set(sessionId, text)
  } else {
    drafts.delete(sessionId)
    skillSelections.delete(sessionId)
  }
}

export function getComposerSkillSelections(sessionId: string): ServerSkill[] {
  return skillSelections.get(sessionId) ?? []
}

export function setComposerSkillSelections(sessionId: string, skills: ServerSkill[]): void {
  if (skills.length) skillSelections.set(sessionId, skills)
  else skillSelections.delete(sessionId)
}

export function clearComposerDraft(sessionId: string): void {
  drafts.delete(sessionId)
  skillSelections.delete(sessionId)
}
