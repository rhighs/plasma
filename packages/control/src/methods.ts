export * as Methods from "./methods.js"

/**
 * Every method the relay will carry, and whether its payload is the work
 * itself.
 *
 * One table rather than two sets, because the two decisions are one decision:
 * adding a method to the relay is a security choice, and deciding whether its
 * payload is content is the second half of it. Held as a record, an entry
 * cannot be added without answering both — with two independent sets, a method
 * added to the allowlist silently defaulted to "metadata" and relayed its
 * payloads on a machine whose owner believed content was refused.
 *
 * `metadata` does not mean uninteresting: a session title, a workspace path and
 * an interrupt are all metadata, and they stay available on a metadata-only
 * machine because refusing them would make the product unusable without making
 * it safer.
 */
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
