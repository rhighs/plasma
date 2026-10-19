import { expect } from "bun:test"
import { Effect } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

type Summary = { channel: { id: string; name: string }; unread: number }
type Post = { seq: number }

it.live("lists, creates, posts to and reads channels as the user", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-channel-api-")))
    const handler = yield* ServerFetch.make({
      app: { version: "test-version" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const call = <T>(method: string, path: string, body?: unknown) =>
      Effect.promise(async () => {
        const res = await handler(
          new Request(`http://supercode.local${path}`, {
            method,
            headers: { "content-type": "application/json" },
            ...(body === undefined ? {} : { body: JSON.stringify(body) }),
          }),
        )
        return { status: res.status, body: (await res.json()) as T }
      })
    const session = () =>
      call<{ data: { id: string } }>("POST", "/api/session", { location: { directory: tmp.path } }).pipe(
        Effect.map((res) => res.body.data.id),
      )
    const root = yield* session()
    const other = yield* session()

    const listed = yield* call<{ data: Summary[] }>("GET", `/api/session/${root}/channel`)
    expect(listed.status).toBe(200)
    expect(listed.body.data.map((item) => item.channel.name)).toContain("tree")

    const created = yield* call<{ id: string }>("POST", `/api/session/${root}/channel`, {
      name: "#Plans",
      topic: "the plan",
    })
    expect(created).toMatchObject({ status: 200, body: { name: "plans", topic: "the plan", rule: "static" } })
    const channelID = created.body.id
    expect((yield* call("POST", `/api/session/${root}/channel`, { name: "plans" })).status).toBe(400)

    const plain = yield* call("POST", `/api/session/${root}/channel/${channelID}/post`, { text: "hello" })
    expect(plain).toMatchObject({ status: 200, body: { post: { from: "user", seq: 1, text: "hello" }, pushed: 0 } })
    const mention = yield* call("POST", `/api/session/${root}/channel/${channelID}/post`, { text: `@${root} look` })
    expect(mention).toMatchObject({ status: 200, body: { post: { seq: 2, mentions: [root] }, pushed: 1 } })

    expect((yield* call<{ data: Post[] }>("GET", `/api/session/${root}/channel/${channelID}/post`)).body.data).toEqual(
      [],
    )
    const read = yield* call<{ data: Post[] }>("GET", `/api/session/${root}/channel/${channelID}/post?since=0`)
    expect(read.status).toBe(200)
    expect(read.body.data.map((post) => post.seq)).toEqual([1, 2])
    expect(
      (yield* call<{ data: Post[] }>("GET", `/api/session/${root}/channel/${channelID}/post?last=1`)).body.data.map(
        (post) => post.seq,
      ),
    ).toEqual([2])
    const summary = (yield* call<{ data: Summary[] }>("GET", `/api/session/${root}/channel`)).body.data.find(
      (item) => item.channel.id === channelID,
    )
    expect(summary?.unread).toBe(0)

    expect(yield* call("GET", `/api/session/${root}/channel/chn_missing/post`)).toMatchObject({
      status: 404,
      body: { _tag: "ChannelNotFoundError" },
    })
    expect(yield* call("GET", `/api/session/${other}/channel/${channelID}/post`)).toMatchObject({
      status: 400,
      body: { _tag: "InvalidRequestError" },
    })
    expect(yield* call("POST", `/api/session/${other}/channel/${channelID}/post`, { text: "sneak" })).toMatchObject({
      status: 400,
      body: { _tag: "InvalidRequestError" },
    })
    const postID = "chp_retry000000000000000000"
    const retry = { id: postID, text: "retried" }
    const sent = yield* call<{ post: Post & { id: string } }>(
      "POST",
      `/api/session/${root}/channel/${channelID}/post`,
      retry,
    )
    const resent = yield* call<{ post: Post & { id: string } }>(
      "POST",
      `/api/session/${root}/channel/${channelID}/post`,
      retry,
    )
    expect(sent.body.post.id).toBe(postID)
    expect(resent).toMatchObject({ status: 200, body: { post: sent.body.post, pushed: 0 } })
    expect(
      (yield* call<{ data: Post[] }>("GET", `/api/session/${root}/channel/${channelID}/post?since=2`)).body.data,
    ).toHaveLength(1)
    expect(
      yield* call("POST", `/api/session/${root}/channel/${channelID}/post`, { id: postID, text: "different" }),
    ).toMatchObject({ status: 400, body: { _tag: "InvalidRequestError" } })
    expect((yield* call("GET", "/api/session/ses_missing/channel")).status).toBe(404)
  }),
)
