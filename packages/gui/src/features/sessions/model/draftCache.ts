/**
 * Composer drafts keyed by session id. Lives outside the React tree, so a draft
 * survives closing and reopening the pane but not an app restart or full reload.
 */
import type { McpTag } from "./mcpPicker"
import type { ServerSkill } from "../../skills/model/skills"

const drafts = new Map<string, string>()
const mcpTags = new Map<string, McpTag[]>()
const skillSelections = new Map<string, ServerSkill[]>()

export function getComposerDraft(sessionId: string): string | undefined {
  return drafts.get(sessionId)
}

export function setComposerDraft(sessionId: string, text: string): void {
  if (text) {
    drafts.set(sessionId, text)
  } else {
    drafts.delete(sessionId)
    mcpTags.delete(sessionId)
    skillSelections.delete(sessionId)
  }
}

export function getComposerMcpTags(sessionId: string): McpTag[] {
  return mcpTags.get(sessionId) ?? []
}

export function getComposerSkillSelections(sessionId: string): ServerSkill[] {
  return skillSelections.get(sessionId) ?? []
}

export function setComposerSkillSelections(sessionId: string, skills: ServerSkill[]): void {
  if (skills.length) skillSelections.set(sessionId, skills)
  else skillSelections.delete(sessionId)
}

export function setComposerMcpTags(sessionId: string, tags: McpTag[]): void {
  if (tags.length > 0) {
    mcpTags.set(sessionId, tags)
  } else {
    mcpTags.delete(sessionId)
  }
}

export function clearComposerDraft(sessionId: string): void {
  drafts.delete(sessionId)
  mcpTags.delete(sessionId)
  skillSelections.delete(sessionId)
}
