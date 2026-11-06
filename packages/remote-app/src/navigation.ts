import { useRouter } from "expo-router"

/**
 * Small navigation helpers the route files share.
 *
 * They live outside `src/app` on purpose: every file in the app directory is a
 * route, so a helper module there would become a URL.
 */

/** A query parameter may repeat; the route uses the first value. */
export function first(value: string | string[] | undefined): string | undefined {
  return Array.isArray(value) ? value[0] : value
}

/** Back when there is history, otherwise the fallback — a deep link has none. */
export function useBack(fallback: string): () => void {
  const router = useRouter()
  return () => {
    if (router.canGoBack()) router.back()
    else router.replace(fallback)
  }
}

/** The session a pathname addresses, when it addresses one. */
export function sessionFromPath(
  pathname: string,
): { readonly machineID: string; readonly sessionID: string } | undefined {
  const match = /^\/machine\/([^/]+)\/session\/([^/]+)/.exec(pathname)
  if (match === null) return undefined
  return { machineID: decodeURIComponent(match[1] ?? ""), sessionID: decodeURIComponent(match[2] ?? "") }
}
