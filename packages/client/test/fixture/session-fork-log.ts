export const forkV2 = {
  id: "evt_fork_v2",
  created: 10,
  type: "session.forked",
  durable: { aggregateID: "ses_test", seq: 0, version: 2 },
  data: {
    sessionID: "ses_test",
    parentID: "ses_parent",
    boundary: { type: "through", messageID: "msg_before" },
  },
}

export const forkV3 = {
  id: "evt_fork_v3",
  created: 11,
  type: "session.forked",
  durable: { aggregateID: "ses_test", seq: 1, version: 3 },
  data: {
    sessionID: "ses_test",
    parentID: "ses_parent",
    boundary: { type: "empty" },
    appended: {
      question: "Why?",
      answer: "Because.",
      agent: "build",
      model: { id: "model", providerID: "provider" },
    },
  },
}

export const frame = (...events: ReadonlyArray<unknown>) =>
  events.map((event) => `data: ${JSON.stringify(event)}\n\n`).join("")
