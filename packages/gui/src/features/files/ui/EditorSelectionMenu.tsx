import { useEffect, useRef, useState } from "react"
import { MessageSquarePlus } from "../../../shared/ui/icons"
import { Popover } from "../../../shared/ui/Popover"
import { MOD } from "../../../platform/tauri/platform"
import { anchorKey, formatSelectionContext, type SelectionAnchor } from "../model/selectionContext"
import { requestAddToChat } from "../../sessions/model/quoteDraft"

export type EditorSelectionTarget = {
  anchor: SelectionAnchor
  rect: DOMRect
}

const drafts = new Map<string, string>()

const BTN =
  "flex h-7 items-center gap-1.5 rounded-lg px-2 font-sans text-[13px] leading-none text-content outline-none ring-accent/40 hover:bg-content/5 focus-visible:ring-2"

export function EditorSelectionMenu({
  selection,
  isStale,
  onReview,
  onDismiss,
}: {
  selection: EditorSelectionTarget | null
  isStale: (anchor: SelectionAnchor) => boolean
  onReview?: (anchor: SelectionAnchor, comment: string) => void
  onDismiss: () => void
}) {
  const key = selection ? anchorKey(selection.anchor) : null
  const [comment, setComment] = useState("")
  const [commenting, setCommenting] = useState(false)
  const [stale, setStale] = useState(false)
  const commentRef = useRef(comment)
  commentRef.current = comment
  const onDismissRef = useRef(onDismiss)
  onDismissRef.current = onDismiss

  useEffect(() => {
    const draft = key ? (drafts.get(key) ?? "") : ""
    setComment(draft)
    setCommenting(draft.length > 0)
    setStale(false)
    if (!key) return
    return () => {
      if (commentRef.current.trim()) drafts.set(key, commentRef.current)
      else drafts.delete(key)
    }
  }, [key])

  useEffect(() => {
    if (!selection) return
    const dismiss = () => {
      if (commentRef.current.trim()) return
      onDismissRef.current()
    }
    window.addEventListener("scroll", dismiss, true)
    window.addEventListener("resize", dismiss)
    return () => {
      window.removeEventListener("scroll", dismiss, true)
      window.removeEventListener("resize", dismiss)
    }
  }, [selection])

  if (!selection) return null

  const addToChat = () => {
    if (isStale(selection.anchor)) {
      setStale(true)
      return
    }
    requestAddToChat(formatSelectionContext(selection.anchor, comment), "plain")
    drafts.delete(key!)
    setComment("")
    onDismiss()
  }

  const review = () => {
    if (isStale(selection.anchor)) {
      setStale(true)
      return
    }
    onReview?.(selection.anchor, comment)
    drafts.delete(key!)
    setComment("")
    onDismiss()
  }

  return (
    <Popover
      anchor={selection.rect}
      side="top"
      align="center"
      gap={6}
      width={commenting ? 320 : undefined}
      onDismiss={onDismiss}
      role="toolbar"
      aria-label="Selected code actions"
      className="p-1"
    >
      {stale ? (
        <p role="alert" className="px-2 py-1 font-sans text-[12px] text-content/70">
          This code changed since you selected it. Select it again to continue.
        </p>
      ) : null}
      {commenting ? (
        <textarea
          autoFocus
          rows={3}
          value={comment}
          aria-label="Comment on selection"
          placeholder="Leave a comment…"
          onChange={(event) => {
            setComment(event.target.value)
            setStale(false)
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
              event.preventDefault()
              addToChat()
            }
          }}
          className="mb-1 max-h-40 min-h-18 w-full resize-y rounded-lg border border-content/10 bg-background-base/70 px-2.5 py-2 text-[13px] leading-5 text-content outline-none placeholder:text-content/35 focus:border-content/20"
        />
      ) : null}
      <div className="flex items-center gap-1">
        {commenting ? null : (
          <button
            type="button"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => setCommenting(true)}
            className={BTN}
          >
            Comment
          </button>
        )}
        <button type="button" onMouseDown={(event) => event.preventDefault()} onClick={addToChat} className={BTN}>
          <MessageSquarePlus aria-hidden="true" className="size-3.5" strokeWidth={1.75} />
          Add to chat
        </button>
        {onReview ? (
          <button type="button" onMouseDown={(event) => event.preventDefault()} onClick={review} className={BTN}>
            Review
          </button>
        ) : null}
        {commenting ? <span className="ml-auto pr-1 text-[10px] text-content/35">{MOD}↩ to add</span> : null}
      </div>
    </Popover>
  )
}
