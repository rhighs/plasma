export * as Methods from "./methods.js"

// One record, not two sets: an entry cannot be added without deciding whether its payload is content.
// `metadata` does not mean unimportant; those methods stay available on metadata-only machines.
export type MethodPolicy = "content" | "metadata"

export const relayMethods: Readonly<Record<string, MethodPolicy>> = {
  "session.list": "metadata",
  "session.get": "metadata",
  "session.create": "metadata",
  "session.prompt": "content",
  "session.active": "metadata",
  "session.messages": "content",
  "session.interrupt": "metadata",
  "session.diff": "content",
  "session.inbox.list": "content",
  "session.inbox.cancel": "metadata",
  "session.permission.list": "content",
  // The reply carries an optional free-text message from the user, which is
  // content. It is classified as metadata because refusing the reply would
  // strand an approval on a metadata-only machine, and the decision to relay
  // the text is the owner's to make rather than a side effect of the policy.
  "session.permission.reply": "metadata",
  "project.list": "metadata",
  "location.get": "metadata",
  "worktree.list": "metadata",
  "task.list": "metadata",
  "workflow.list": "metadata",
}
