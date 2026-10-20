/**
 * Nonce for runtime `<style>` tags. A nonce in `style-src` makes browsers ignore
 * `'unsafe-inline'`, blocking CodeMirror's injected styles. tauri.conf.json
 * disables that nonce rewriting, so this is "" today.
 */
const styleNonce = document.querySelector<HTMLStyleElement>("style[nonce]")?.nonce ?? ""

export function cspStyleNonce(): string {
  return styleNonce
}
