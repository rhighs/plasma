// Branded HTML pages for local OAuth callback servers.
//
// These are served by the loopback HTTP servers that finish an OAuth exchange
// (MCP, Codex/ChatGPT, xAI, Snowflake, DigitalOcean, ...). The functions return
// a fully self-contained HTML string with no external assets, so they work
// offline and drop into any transport (`res.end(...)`, Effect `response.end`,
// etc.).

export interface CallbackPageOptions {
  /** Friendly integration name shown as a subtitle, e.g. "xAI", "Snowflake", "MCP". */
  provider?: string
  /** Attempt to close the window shortly after success. Defaults to true. */
  autoClose?: boolean
}

export function success(options?: CallbackPageOptions) {
  const provider = options?.provider
  return renderDocument({
    title: "Authorization successful",
    body: renderCard({
      status: "success",
      headline: "Authorization successful",
      message: provider ? `supercode is now connected to ${escapeHtml(provider)}.` : "supercode is now authorized.",
      footnote: CLOSE_OK,
    }),
    script: options?.autoClose === false ? undefined : AUTO_CLOSE_SCRIPT,
  })
}

export function error(detail: string, options?: CallbackPageOptions) {
  const provider = options?.provider
  return renderDocument({
    title: "Authorization failed",
    body: renderCard({
      status: "error",
      headline: "Authorization failed",
      message: provider
        ? `supercode couldn't finish connecting to ${escapeHtml(provider)}.`
        : "supercode couldn't complete authorization.",
      detail,
      footnote: CLOSE_FAIL,
    }),
  })
}

export interface BootstrapOptions {
  /** Same-origin path the in-browser script POSTs the parsed callback to. */
  tokenPath: string
  provider?: string
}

// For flows where the credential arrives in the URL fragment (implicit grant),
// the browser must relay it back to the loopback server. This renders a pending
// page whose script reads the fragment, POSTs it to `tokenPath`, then resolves
// to the success or error state in place.
export function bootstrap(options: BootstrapOptions) {
  return renderDocument({
    title: "Finishing sign-in",
    body: renderCard({
      status: "pending",
      headline: "Finishing sign-in",
      message: options.provider
        ? `Completing your ${escapeHtml(options.provider)} authorization.`
        : "Completing authorization.",
      footnote: "You can close this tab once sign-in finishes.",
    }),
    script: bootstrapScript(options),
  })
}

export * as OauthCallbackPage from "./page.js"

type Status = "pending" | "success" | "error"

const CLOSE_OK = "You can close this tab."
const CLOSE_FAIL = "You can close this tab and try again from supercode."

function renderCard(input: { status: Status; headline: string; message: string; detail?: string; footnote: string }) {
  const detail = input.detail?.trim()
  return `<main class="page" id="sc-card" data-status="${input.status}" role="status" aria-live="polite">
      <div class="brand"><span class="mark" aria-hidden="true">◆</span> supercode</div>
      <h1 class="headline"><span class="glyph" aria-hidden="true"></span><span id="sc-headline">${escapeHtml(input.headline)}</span></h1>
      <p class="message" id="sc-message">${input.message}</p>
      <pre class="detail" id="sc-detail"${detail ? "" : " hidden"}>${detail ? escapeHtml(detail) : ""}</pre>
      <p class="footnote" id="sc-footnote">${escapeHtml(input.footnote)}</p>
    </main>`
}

function renderDocument(input: { title: string; body: string; script?: string }) {
  return `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <meta name="robots" content="noindex" />
    <title>${escapeHtml(input.title)} · supercode</title>
    <style>${STYLES}</style>
  </head>
  <body>
    ${input.body}${input.script ? `\n    <script>${input.script}</script>` : ""}
  </body>
</html>`
}

const AUTO_CLOSE_SCRIPT = `setTimeout(function(){try{window.close()}catch(e){}},2500)`

function bootstrapScript(options: BootstrapOptions) {
  return `var PROVIDER=${scriptString(options.provider ?? "")};
var TOKEN_URL=new URL(${scriptString(options.tokenPath)},window.location.origin).href;
(function(){
  var card=document.getElementById("sc-card"),headline=document.getElementById("sc-headline"),message=document.getElementById("sc-message"),detail=document.getElementById("sc-detail"),footnote=document.getElementById("sc-footnote");
  function fail(text){card.dataset.status="error";headline.textContent="Authorization failed";message.textContent=PROVIDER?("supercode couldn't finish connecting to "+PROVIDER+"."):"supercode couldn't complete authorization.";if(text){detail.textContent=text;detail.hidden=false}footnote.textContent=${scriptString(CLOSE_FAIL)}}
  function ok(){card.dataset.status="success";headline.textContent="Authorization successful";message.textContent=PROVIDER?("supercode is now connected to "+PROVIDER+"."):"supercode is now authorized.";detail.hidden=true;footnote.textContent=${scriptString(CLOSE_OK)};setTimeout(function(){try{window.close()}catch(e){}},2500)}
  try{
    var hash=new URLSearchParams((window.location.hash||"").slice(1));
    var search=new URLSearchParams(window.location.search||"");
    var err=hash.get("error")||search.get("error");
    var errDescription=hash.get("error_description")||search.get("error_description");
    var body=err?{error:err,error_description:errDescription||""}:{access_token:hash.get("access_token")||"",expires_in:hash.get("expires_in")||"0",state:hash.get("state")||""};
    fetch(TOKEN_URL,{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(body)}).then(function(res){
      if(!res.ok)return res.text().catch(function(){return""}).then(function(t){throw new Error(t||("callback failed ("+res.status+")"))});
      if(err){fail(errDescription||err);return}
      ok();
    }).catch(function(e){fail(String(e&&e.message?e.message:e))});
  }catch(e){fail(String(e&&e.message?e.message:e))}
})()`
}

function scriptString(value: string) {
  return JSON.stringify(value).replaceAll("<", "\\u003c")
}

function escapeHtml(value: string) {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;")
}

const LIGHT_VARS = `
    --sc-bg: #fafaf8;
    --sc-text: #18181b;
    --sc-muted: #71717a;
    --sc-rule: #e4e4e7;
    --sc-accent: #3d5afe;
    --sc-error: #d14343;`

const DARK_VARS = `
    --sc-bg: #0b0c0e;
    --sc-text: #fafaf8;
    --sc-muted: #a1a1aa;
    --sc-rule: #2a2c31;
    --sc-accent: #3d5afe;
    --sc-error: #e5605a;`

const STYLES = `
  :root { color-scheme: dark light;${DARK_VARS}
    --sc-sans: Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
    --sc-mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace;
  }
  @media (prefers-color-scheme: light) { :root:not([data-theme="dark"]) {${LIGHT_VARS} } }
  :root[data-theme="light"] {${LIGHT_VARS} }
  :root[data-theme="dark"] {${DARK_VARS} }

  * { box-sizing: border-box; }
  html, body { margin: 0; min-height: 100%; }
  body {
    min-height: 100vh;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 48px 24px;
    background: var(--sc-bg);
    color: var(--sc-text);
    font-family: var(--sc-sans);
    font-size: 16px;
    line-height: 1.6;
    -webkit-font-smoothing: antialiased;
    text-rendering: optimizeLegibility;
  }
  .page { width: min(100%, 30rem); margin-bottom: 8vh; }
  .brand { font-size: 0.9375rem; font-weight: 500; letter-spacing: -0.01em; color: var(--sc-text); margin-bottom: 4.5rem; }
  .mark { color: var(--sc-accent); margin-right: 0.25rem; }
  .headline { display: flex; align-items: baseline; gap: 0.75rem; margin: 0; font-size: 1.5rem; font-weight: 500; line-height: 1.3; letter-spacing: -0.02em; }
  .glyph { flex: none; width: 1.25rem; font-size: 1.25rem; }
  .page[data-status="success"] .glyph::before { content: "✓"; color: var(--sc-text); }
  .page[data-status="error"] .glyph::before { content: "×"; color: var(--sc-error); }
  .page[data-status="pending"] .glyph::before { content: "◆"; color: var(--sc-accent); animation: sc-pulse 1.2s ease-in-out infinite; }
  .message { margin: 0.75rem 0 0 2rem; color: var(--sc-text); opacity: 0.86; }
  .detail {
    margin: 1.5rem 0 0 2rem;
    padding: 0 0 0 1rem;
    border-left: 1px solid var(--sc-rule);
    font-family: var(--sc-mono);
    font-size: 0.8125rem;
    line-height: 1.6;
    color: var(--sc-muted);
    white-space: pre-wrap;
    word-break: break-word;
    max-height: 10rem;
    overflow: auto;
  }
  .detail[hidden] { display: none; }
  .footnote { margin: 3rem 0 0 2rem; font-size: 0.875rem; color: var(--sc-muted); }
  @keyframes sc-pulse { 0%, 100% { opacity: 0.35; } 50% { opacity: 1; } }
  @media (prefers-reduced-motion: reduce) { .page[data-status="pending"] .glyph::before { animation: none; } }
`
