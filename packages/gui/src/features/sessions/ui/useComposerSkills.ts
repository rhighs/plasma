import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import {
  loadSkills,
  SKILLS_CHANGE_EVENT,
  hasNativeCommands,
  subscribeSkills,
  mergeCatalog,
  peekSkills,
  skillCatalogKey,
  type Skill,
  type SkillCatalogContext,
} from "../../skills/model/skills"
import type { HarnessId } from "../model/session"
import { SUPERCODE_CONNECTION_CHANGE_EVENT } from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type ComposerSkillContextToken = {
  key: string
  generation: number
}

type ComposerSkillState = {
  key: string
  skills: Skill[]
}

export function nextComposerSkillContextToken(
  current: ComposerSkillContextToken | null,
  key: string,
): ComposerSkillContextToken {
  if (current?.key === key) return current
  return { key, generation: (current?.generation ?? -1) + 1 }
}

export function pickerSkillLoadOptions(harness: HarnessId): { refresh: true } | undefined {
  return hasNativeCommands(harness) ? undefined : { refresh: true }
}

export function visibleComposerSkills(
  state: ComposerSkillState,
  currentKey: string,
  cached: Skill[] | null,
  fallback: Skill[],
): Skill[] {
  return state.key === currentKey ? state.skills : (cached ?? fallback)
}

export function useComposerSkills(input: {
  harness: HarnessId
  executionCwd: string
  sessionId?: string
  pickerOpen: boolean
}) {
  const context = useMemo<SkillCatalogContext>(
    () => ({
      harness: input.harness,
      cwd: input.executionCwd,
      sessionId: input.sessionId,
    }),
    [input.executionCwd, input.harness, input.sessionId],
  )
  const contextKey = skillCatalogKey(context)
  const fallback = useMemo<Skill[]>(
    () => (input.harness === "supercode" || hasNativeCommands(input.harness) ? [] : mergeCatalog([])),
    [input.harness],
  )
  const [error, setError] = useState<string | null>(null)
  const [loading, setLoading] = useState(input.harness === "supercode")
  const currentToken = useRef<ComposerSkillContextToken | null>(null)
  currentToken.current = nextComposerSkillContextToken(currentToken.current, contextKey)
  const contextToken = currentToken.current
  const [state, setState] = useState<ComposerSkillState>(() => ({
    key: contextKey,
    skills: peekSkills(context) ?? fallback,
  }))

  const isCurrent = useCallback((token: ComposerSkillContextToken) => currentToken.current === token, [])
  const commit = useCallback(
    (token: ComposerSkillContextToken, skills: Skill[]) => {
      if (!isCurrent(token)) return false
      setState({ key: token.key, skills })
      return true
    },
    [isCurrent],
  )
  const refresh = useCallback(
    async (options?: { refresh?: boolean }) => {
      const token = contextToken
      if (context.harness === "supercode" && isCurrent(token)) {
        setLoading(true)
        setError(null)
      }
      try {
        const next = await loadSkills(context, options)
        if (commit(token, next)) {
          setLoading(false)
          setError(null)
        }
        return isCurrent(token) ? next : null
      } catch (cause) {
        if (isCurrent(token)) {
          setState({ key: token.key, skills: [] })
          setError(cause instanceof Error ? cause.message : String(cause))
          setLoading(false)
        }
        return null
      }
    },
    [commit, context, contextToken, isCurrent],
  )

  useEffect(() => {
    return subscribeSkills(context, (skills) => commit(contextToken, skills))
  }, [commit, context, contextToken])

  useEffect(() => {
    const cached = peekSkills(context)
    if (cached && context.harness !== "supercode") commit(contextToken, cached)
    void refresh(context.harness === "supercode" ? { refresh: true } : undefined)
  }, [commit, context, contextToken, refresh])

  useEffect(() => {
    const onChange = (): void => {
      if (!hasNativeCommands(context.harness)) void refresh({ refresh: true })
    }
    window.addEventListener(SKILLS_CHANGE_EVENT, onChange)
    window.addEventListener("online", onChange)
    if (context.harness === "supercode") window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
    return () => {
      window.removeEventListener(SKILLS_CHANGE_EVENT, onChange)
      window.removeEventListener("online", onChange)
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
    }
  }, [context.harness, refresh])

  useEffect(() => {
    if (!input.pickerOpen) return
    void refresh(pickerSkillLoadOptions(input.harness)).catch(() => undefined)
  }, [input.harness, input.pickerOpen, refresh])

  return {
    contextKey,
    contextToken,
    isCurrent,
    refresh,
    error: state.key === contextKey ? error : null,
    loading: state.key !== contextKey || loading,
    skills: visibleComposerSkills(
      state,
      contextKey,
      context.harness === "supercode" ? null : peekSkills(context),
      fallback,
    ),
  }
}
