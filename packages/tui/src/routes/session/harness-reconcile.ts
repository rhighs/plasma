import { isInvalidCursorError, type SupercodeClient } from "@supercode/client"

type HarnessApi = Pick<SupercodeClient["harness"], "detail" | "log">

/**
 * `harness.detail` reads the projected snapshot and capability matrix from
 * one server boundary. Confirm its watermark against the durable log before
 * treating it as fresh; a concurrent fact or expired cursor is resolved by
 * replacing the entire projection, never by trusting a live event alone.
 */
export async function reconcileHarness(api: HarnessApi, sessionID: string) {
  const detail = await api.detail({ sessionID })
  const cursor = detail.snapshot.cursor
  if (cursor === undefined) return detail

  try {
    const replay = await api.log({ sessionID, after: cursor.watermark, limit: 1 })
    if (replay.length === 0) return detail
  } catch (error) {
    if (!isInvalidCursorError(error)) throw error
  }

  return api.detail({ sessionID })
}
