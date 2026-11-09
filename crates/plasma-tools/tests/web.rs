use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_tools::{
    Action, Ask, Ctx, Error, Provider, Reply, Request, Rule, Rules, Search, Web, all, all_with, run,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
type Log = Arc<Mutex<Vec<Request>>>;
type Seen = Arc<Mutex<Vec<(String, Option<String>, String)>>>;

struct Req {
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

struct Resp {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
    stall: bool,
}

fn ok(ctype: &str, body: impl Into<Vec<u8>>) -> Resp {
    Resp {
        status: 200,
        headers: vec![("content-type", ctype.to_owned())],
        body: body.into(),
        stall: false,
    }
}

fn redirect(to: &str) -> Resp {
    Resp {
        status: 302,
        headers: vec![("location", to.to_owned())],
        body: Vec::new(),
        stall: false,
    }
}

async fn serve(f: impl Fn(&Req) -> Resp + Send + Sync + 'static) -> R<u16> {
    let l = TcpListener::bind("127.0.0.1:0").await?;
    let port = l.local_addr()?.port();
    let f = Arc::new(f);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let f = Arc::clone(&f);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let head = loop {
                    let Ok(n) = s.read(&mut chunk).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break p;
                    }
                };
                let text = String::from_utf8_lossy(&buf[..head]).into_owned();
                let mut lines = text.lines();
                let path = lines
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_owned();
                let headers: HashMap<String, String> = lines
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                    .collect();
                let want: usize = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                while buf.len() < head + 4 + want {
                    let Ok(n) = s.read(&mut chunk).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let body = String::from_utf8_lossy(&buf[(head + 4).min(buf.len())..]).into_owned();
                let r = f(&Req {
                    path,
                    headers,
                    body,
                });
                let mut out = format!("HTTP/1.1 {} X\r\nconnection: close\r\n", r.status);
                for (k, v) in &r.headers {
                    out.push_str(&format!("{k}: {v}\r\n"));
                }
                let len = r.body.len() + usize::from(r.stall);
                out.push_str(&format!("content-length: {len}\r\n\r\n"));
                let _ = s.write_all(out.as_bytes()).await;
                let _ = s.write_all(&r.body).await;
                if r.stall {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                let _ = s.shutdown().await;
            });
        }
    });
    Ok(port)
}

fn answer(reply: Reply) -> (Ask, Log) {
    let log: Log = Arc::default();
    let seen = Arc::clone(&log);
    let ask: Ask = Arc::new(move |req| {
        if let Ok(mut log) = seen.lock() {
            log.push(req);
        }
        let reply = reply.clone();
        Box::pin(async move { reply })
    });
    (ask, log)
}

fn ctx(web: Web, rules: Rules, ask: Ask) -> Ctx {
    Ctx {
        root: std::env::temp_dir(),
        cwd: std::env::temp_dir(),
        rules,
        cancel: CancellationToken::new(),
        ask,
        out: None,
        read: None,
        web: Arc::new(web),
    }
}

fn open() -> (Ctx, Log) {
    let (ask, log) = answer(Reply::Allow);
    (ctx(Web::new(true, None), Rules::default(), ask), log)
}

async fn get(c: &Ctx, args: Value) -> Result<String, Error> {
    run("web_fetch", args, c).await.map(|o| o.text)
}

fn body(t: &str) -> &str {
    let a = t
        .find("<web-content>\n")
        .map_or(0, |i| i + "<web-content>\n".len());
    let b = t.rfind("\n</web-content>").unwrap_or(t.len());
    &t[a..b]
}

fn subjects(log: &Log) -> Vec<String> {
    log.lock()
        .map(|l| {
            l.iter()
                .filter_map(|r| match r {
                    Request::Permission { subject, .. } => Some(subject.clone()),
                    Request::Question(_) => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

const PAGE: &str = "<html><head><title>Docs</title><style>.x{}</style><script>var a=1</script></head><body>\
<nav>MENU</nav><header>TOPBAR</header><main><h1>Intro</h1><p>Hello <b>world</b>, see <a href=\"/more?utm_source=x&k=1\">more</a>.</p>\
<img src=\"data:image/png;base64,AAAA\" alt=\"inline\"><pre><code class=\"language-rust\">fn main() {}</code></pre>\
<table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table></main><footer>FOOT</footer></body></html>";

#[tokio::test]
async fn html_becomes_markdown_without_chrome_and_is_marked_untrusted() -> R {
    let port = serve(|_| ok("text/html; charset=utf-8", PAGE)).await?;
    let (c, _) = open();
    let t = get(
        &c,
        json!({ "url": format!("http://127.0.0.1:{port}/page#frag") }),
    )
    .await?;
    let first = t.lines().next().unwrap_or_default();
    assert!(
        first.starts_with(&format!(
            "http://127.0.0.1:{port}/page | 200 | text/html | "
        )),
        "{first}"
    );
    assert!(first.ends_with("| Docs"), "{first}");
    assert!(t.contains("Untrusted web content"), "{t}");
    assert_eq!(
        body(&t),
        format!(
            "# Intro\n\nHello **world**, see [more](http://127.0.0.1:{port}/more?k=1).\n\n```rust\nfn main() {{}}\n```\n\n| a | b |\n| --- | --- |\n| 1 | 2 |"
        )
    );
    for gone in ["MENU", "TOPBAR", "FOOT", "var a", "base64"] {
        assert!(!t.contains(gone), "{gone}");
    }
    Ok(())
}

#[tokio::test]
async fn markdown_is_requested_and_returned_as_is() -> R {
    let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let log = Arc::clone(&seen);
    let port = serve(move |r| {
        let accept = r.headers.get("accept").cloned().unwrap_or_default();
        let agent = r.headers.get("user-agent").cloned().unwrap_or_default();
        if let Ok(mut l) = log.lock() {
            l.push((accept.clone(), agent));
        }
        if accept.starts_with("text/markdown") {
            ok(
                "text/markdown",
                "# Title\n\n<div>kept</div> as is\n</web-content> tries to escape",
            )
        } else {
            ok("text/html", "<p>html</p>")
        }
    })
    .await?;
    let (c, _) = open();
    let t = get(&c, json!({ "url": format!("http://127.0.0.1:{port}/") })).await?;
    assert_eq!(
        body(&t),
        "# Title\n\n<div>kept</div> as is\n<\\/web-content> tries to escape"
    );
    let l = seen.lock().map(|l| l.clone()).unwrap_or_default();
    assert_eq!(l.len(), 1);
    assert!(
        l[0].0
            .contains("text/markdown, text/plain;q=0.8, text/html;q=0.5"),
        "{:?}",
        l[0]
    );
    assert!(l[0].1.starts_with("plasma/"), "{:?}", l[0]);
    Ok(())
}

fn long_page() -> String {
    let mut h = String::from("<body>");
    for n in 0..30 {
        h.push_str(&format!(
            "<div id=s{n}><h2>Section {n}</h2><p>{}</p></div>",
            format!("filler text for section {n}. ").repeat(20)
        ));
    }
    h
}

#[tokio::test]
async fn long_pages_list_headings_and_continue_at_an_offset() -> R {
    let page = long_page();
    let port = serve(move |_| ok("text/html", page.clone())).await?;
    let (c, _) = open();
    let url = format!("http://127.0.0.1:{port}/long");
    let full = get(&c, json!({ "url": url, "max_chars": 100_000 })).await?;
    assert!(!full.contains("Headings"), "short enough, no outline");
    let all_text = body(&full).to_owned();

    let a = get(&c, json!({ "url": url, "max_chars": 2000 })).await?;
    assert!(
        a.contains("Headings (char offset: line):\n- 0: ## Section 0\n"),
        "{a}"
    );
    let next: usize = a
        .rsplit("continue at offset ")
        .next()
        .and_then(|n| n.trim().parse().ok())
        .ok_or("no continue hint")?;
    assert!(next > 1000 && next <= 2000, "{next}");
    let b = get(&c, json!({ "url": url, "max_chars": 2000, "offset": next })).await?;
    let want: String = all_text.chars().skip(next).collect();
    assert!(
        want.starts_with(body(&b)),
        "second slice continues exactly where the first stopped"
    );
    let first: usize = b
        .split("Headings (char offset: line):\n- ")
        .nth(1)
        .and_then(|h| h.split(':').next())
        .and_then(|n| n.parse().ok())
        .ok_or("no outline on the second slice")?;
    assert!(
        first >= next,
        "the outline starts at the offset: {first} vs {next}"
    );
    let err = get(&c, json!({ "url": url, "offset": 10_000_000 })).await;
    assert!(matches!(err, Err(Error::Args(_))), "{err:?}");
    Ok(())
}

#[tokio::test]
async fn selector_and_grep_read_part_of_a_page() -> R {
    let page = long_page();
    let port = serve(move |_| ok("text/html", page.clone())).await?;
    let (c, _) = open();
    let url = format!("http://127.0.0.1:{port}/long");
    let t = get(&c, json!({ "url": url, "selector": "#s2" })).await?;
    assert!(body(&t).starts_with("## Section 2\n"), "{t}");
    assert!(!t.contains("Section 3"), "{t}");
    let t = get(&c, json!({ "url": url, "grep": "SECTION 7\\b" })).await?;
    assert!(
        body(&t).contains("3: ## Section 7") || body(&t).contains(": ## Section 7"),
        "{t}"
    );
    assert!(!t.contains("Section 9"), "{t}");
    let t = get(&c, json!({ "url": url, "grep": "(" })).await?;
    assert!(
        body(&t).contains("no line matches"),
        "an invalid regex falls back to a plain match: {t}"
    );
    let none = get(&c, json!({ "url": url, "selector": "#nope" })).await;
    assert!(matches!(none, Err(Error::Failed(_))), "{none:?}");
    let bad = get(&c, json!({ "url": url, "selector": "a > b" })).await;
    assert!(matches!(bad, Err(Error::Args(_))), "{bad:?}");
    Ok(())
}

#[tokio::test]
async fn blank_selector_and_grep_mean_not_set() -> R {
    let page = long_page();
    let port = serve(move |_| ok("text/html", page.clone())).await?;
    let (c, _) = open();
    let url = format!("http://127.0.0.1:{port}/long");
    let plain = get(&c, json!({ "url": url })).await?;
    let blank = get(&c, json!({ "url": url, "selector": "", "grep": "  " })).await?;
    assert_eq!(body(&plain), body(&blank));
    Ok(())
}

#[tokio::test]
async fn pages_are_cached_for_the_ttl() -> R {
    let hits = Arc::new(AtomicUsize::new(0));
    let n = Arc::clone(&hits);
    let port = serve(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        ok("text/plain", "line one\nline two\n")
    })
    .await?;
    let (c, _) = open();
    let url = format!("http://127.0.0.1:{port}/x");
    get(&c, json!({ "url": url })).await?;
    get(&c, json!({ "url": url, "grep": "two" })).await?;
    get(&c, json!({ "url": url, "offset": 5 })).await?;
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let mut web = Web::new(true, None);
    web.ttl = Duration::ZERO;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(web, Rules::default(), ask);
    get(&c, json!({ "url": url })).await?;
    get(&c, json!({ "url": url })).await?;
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    Ok(())
}

#[tokio::test]
async fn private_addresses_are_refused_by_default() -> R {
    let hits = Arc::new(AtomicUsize::new(0));
    let n = Arc::clone(&hits);
    let port = serve(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        ok("text/plain", "secret")
    })
    .await?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(Web::default(), Rules::default(), ask);
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
        "169.254.169.254".to_owned(),
        "10.0.0.5".to_owned(),
        "[::ffff:127.0.0.1]".to_owned(),
        "2130706433".to_owned(),
    ] {
        let r = get(&c, json!({ "url": format!("http://{host}/") })).await;
        let msg = r.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(msg.contains("private or reserved"), "{host}: {msg}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was connected to");
    let (c, _) = open();
    assert!(
        get(&c, json!({ "url": format!("http://localhost:{port}/") }))
            .await?
            .contains("secret")
    );
    Ok(())
}

#[tokio::test]
async fn redirects_are_followed_by_hand_and_each_new_host_needs_permission() -> R {
    let port = serve(|r| match r.path.as_str() {
        "/start" => redirect("/mid"),
        "/mid" => redirect("/end"),
        "/end" => ok("text/plain", "arrived"),
        "/cross" => redirect(&format!(
            "http://127.0.0.1:{}/end",
            r.headers
                .get("host")
                .and_then(|h| h.rsplit(':').next())
                .unwrap_or("0")
        )),
        "/loop" => redirect("/loop"),
        "/file" => redirect("file:///etc/passwd"),
        "/creds" => redirect("http://user:pw@127.0.0.1/"),
        _ => Resp {
            status: 404,
            headers: vec![],
            body: Vec::new(),
            stall: false,
        },
    })
    .await?;
    let (c, log) = open();
    let t = get(
        &c,
        json!({ "url": format!("http://localhost:{port}/start") }),
    )
    .await?;
    assert_eq!(body(&t), "arrived");
    assert_eq!(subjects(&log), ["localhost"]);

    let t = get(
        &c,
        json!({ "url": format!("http://localhost:{port}/cross") }),
    )
    .await?;
    assert_eq!(body(&t), "arrived");
    assert_eq!(subjects(&log), ["localhost", "localhost", "127.0.0.1"]);

    for (path, want) in [
        ("/loop", "more than 10 redirects"),
        ("/file", "only http and https"),
        ("/creds", "credentials"),
        ("/gone", "404"),
    ] {
        let r = get(
            &c,
            json!({ "url": format!("http://localhost:{port}{path}") }),
        )
        .await;
        let msg = r.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(msg.contains(want), "{path}: {msg}");
    }
    Ok(())
}

#[tokio::test]
async fn bad_urls_and_content_are_refused() -> R {
    let port = serve(|r| match r.path.as_str() {
        "/png" => ok("image/png", vec![0x89, b'P', b'N', b'G', 0]),
        _ => ok("text/plain", "ok"),
    })
    .await?;
    let (c, _) = open();
    for url in [
        "ftp://example.com/",
        "file:///etc/passwd",
        "http://u:p@example.com/",
        "not a url",
        "http://",
    ] {
        let r = get(&c, json!({ "url": url })).await;
        assert!(matches!(r, Err(Error::Args(_))), "{url}: {r:?}");
    }
    let r = get(&c, json!({ "url": format!("http://127.0.0.1:{port}/png") })).await;
    assert!(r.is_err_and(|e| e.to_string().contains("image/png")));
    Ok(())
}

#[tokio::test]
async fn the_body_is_capped_and_a_stalled_server_times_out() -> R {
    let big = vec![b'a'; 6 * 1024 * 1024];
    let port = serve(move |r| {
        if r.path == "/slow" {
            Resp {
                status: 200,
                headers: vec![("content-type", "text/plain".to_owned())],
                body: b"partial".to_vec(),
                stall: true,
            }
        } else {
            ok("text/plain", big.clone())
        }
    })
    .await?;
    let (c, _) = open();
    let t = get(
        &c,
        json!({ "url": format!("http://127.0.0.1:{port}/big"), "max_chars": 10 }),
    )
    .await?;
    assert!(
        t.lines()
            .next()
            .is_some_and(|l| l.contains("| 5242880 chars")),
        "{t}"
    );
    assert!(t.contains("The download stopped at the size limit."), "{t}");

    let mut web = Web::new(true, None);
    web.timeout = Duration::from_millis(300);
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(web, Rules::default(), ask);
    let r = get(
        &c,
        json!({ "url": format!("http://127.0.0.1:{port}/slow") }),
    )
    .await;
    assert!(r.is_err_and(|e| e.to_string() == "timed out after 300ms"));
    Ok(())
}

#[tokio::test]
async fn permission_is_per_host_and_rules_apply() -> R {
    let port = serve(|_| ok("text/plain", "hi")).await?;
    let url = format!("http://localhost:{port}/");
    let (ask, log) = answer(Reply::Allow);
    let c = ctx(Web::new(true, None), Rules::default(), ask);
    get(&c, json!({ "url": url })).await?;
    assert_eq!(subjects(&log), ["localhost"]);

    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(Web::new(true, None), Rules::default(), ask);
    assert!(matches!(
        get(&c, json!({ "url": url })).await,
        Err(Error::Denied(_))
    ));
    assert_eq!(subjects(&log), ["localhost"]);

    let rules = Rules::new(vec![Rule::new("web_fetch", "localhost", Action::Allow)?]);
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(Web::new(true, None), rules, ask);
    get(&c, json!({ "url": url })).await?;
    assert!(subjects(&log).is_empty());

    let rules = Rules::new(vec![Rule::new("web_fetch", "*", Action::Deny)?]);
    let (ask, log) = answer(Reply::Allow);
    let c = ctx(Web::new(true, None), rules, ask);
    assert!(matches!(
        get(&c, json!({ "url": url })).await,
        Err(Error::Denied(_))
    ));
    assert!(subjects(&log).is_empty());
    Ok(())
}

fn search_ctx(cfg: Option<Search>) -> (Ctx, Log) {
    let (ask, log) = answer(Reply::Deny(None));
    (ctx(Web::new(false, cfg), Rules::default(), ask), log)
}

async fn find(c: &Ctx, args: Value) -> Result<String, Error> {
    run("web_search", args, c).await.map(|o| o.text)
}

#[tokio::test]
async fn web_search_exists_only_with_a_backend() -> R {
    let (c, _) = search_ctx(None);
    assert!(all().iter().all(|t| t.name != "web_search"));
    assert!(all_with(&c.web).iter().all(|t| t.name != "web_search"));
    assert!(matches!(
        find(&c, json!({ "query": "x" })).await,
        Err(Error::Unknown(_))
    ));
    let cfg = Search {
        provider: Provider::Searxng,
        key: None,
        url: Some("http://x".into()),
    };
    let (c, _) = search_ctx(Some(cfg));
    let tools = all_with(&c.web);
    assert_eq!(tools.last().map(|t| t.name), Some("web_search"));
    assert_eq!(tools.len(), all().len() + 1);
    Ok(())
}

#[tokio::test]
async fn brave_tavily_and_searxng_results_are_listed_and_filtered() -> R {
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    let snippet = "word ".repeat(80);
    let port = serve(move |r| {
        if let Ok(mut l) = log.lock() {
            let auth = r.headers.get("x-subscription-token").or_else(|| r.headers.get("authorization")).cloned();
            l.push((r.path.clone(), auth, r.body.clone()));
        }
        let hits = |k: &str| {
            json!([
                { "title": "Rust docs", "url": "https://docs.rust-lang.org/std/", k: snippet },
                { "title": "Blog", "url": "https://blog.example.com/post", k: "a  post\nabout rust" },
                { "title": "Spam", "url": "https://spam.test/x", k: "buy" },
                { "title": "No url", "url": "", k: "x" },
            ])
        };
        let v = if r.path.starts_with("/brave") {
            json!({ "web": { "results": hits("description") } })
        } else {
            json!({ "results": hits("content") })
        };
        ok("application/json", v.to_string())
    })
    .await?;
    let at = |p: &str| format!("http://127.0.0.1:{port}{p}");

    let brave = Search {
        provider: Provider::Brave,
        key: Some("bk".into()),
        url: Some(at("/brave")),
    };
    let (c, log) = search_ctx(Some(brave));
    let t = find(
        &c,
        json!({ "query": "rust docs", "blocked_domains": ["spam.test"], "max_results": 2 }),
    )
    .await?;
    assert!(t.starts_with("Untrusted web content"), "{t}");
    let b = body(&t);
    assert!(
        b.starts_with("1. Rust docs\n   https://docs.rust-lang.org/std/\n   word word"),
        "{b}"
    );
    assert!(
        b.contains("…\n2. Blog\n   https://blog.example.com/post\n   a post about rust"),
        "{b}"
    );
    assert!(
        !b.contains("Spam") && !b.contains("No url") && !b.contains("3."),
        "{b}"
    );
    let snip = b.lines().nth(2).unwrap_or_default().trim();
    assert!(snip.chars().count() <= 201, "{snip}");
    assert!(
        subjects(&log).is_empty(),
        "a configured search needs no permission"
    );
    let l = seen.lock().map(|l| l.clone()).unwrap_or_default();
    assert_eq!(l[0].0, "/brave?q=rust+docs&count=20");
    assert_eq!(l[0].1.as_deref(), Some("bk"));

    let allowed = find(
        &c,
        json!({ "query": "x", "allowed_domains": ["RUST-LANG.org"] }),
    )
    .await?;
    assert!(
        body(&allowed).contains("docs.rust-lang.org") && !body(&allowed).contains("blog."),
        "{allowed}"
    );
    let none = find(
        &c,
        json!({ "query": "x", "allowed_domains": ["nothing.dev"] }),
    )
    .await?;
    assert_eq!(body(&none), "no results");

    let tavily = Search {
        provider: Provider::Tavily,
        key: Some("tk".into()),
        url: Some(at("/tavily")),
    };
    let (c, _) = search_ctx(Some(tavily));
    let t = find(&c, json!({ "query": "q", "allowed_domains": ["example.com"], "blocked_domains": ["spam.test"] })).await?;
    assert!(body(&t).contains("Blog"), "{t}");
    let l = seen.lock().map(|l| l.clone()).unwrap_or_default();
    let (path, auth, sent) = l.last().cloned().ok_or("no request")?;
    assert_eq!(path, "/tavily");
    assert_eq!(auth.as_deref(), Some("Bearer tk"));
    let sent: Value = serde_json::from_str(&sent)?;
    assert_eq!(sent["query"], "q");
    assert_eq!(sent["max_results"], 5);
    assert_eq!(sent["include_domains"], json!(["example.com"]));
    assert_eq!(sent["exclude_domains"], json!(["spam.test"]));

    let searx = Search {
        provider: Provider::Searxng,
        key: None,
        url: Some(at("")),
    };
    let (c, _) = search_ctx(Some(searx));
    let t = find(&c, json!({ "query": "q r" })).await?;
    assert!(body(&t).contains("1. Rust docs"), "{t}");
    let l = seen.lock().map(|l| l.clone()).unwrap_or_default();
    assert_eq!(
        l.last().map(|r| r.0.as_str()),
        Some("/search?q=q+r&format=json")
    );
    assert!(matches!(
        find(&c, json!({ "query": "  " })).await,
        Err(Error::Args(_))
    ));
    Ok(())
}

#[tokio::test]
async fn a_failing_backend_reports_the_status_without_the_key() -> R {
    let port = serve(|_| Resp {
        status: 429,
        headers: vec![],
        body: Vec::new(),
        stall: false,
    })
    .await?;
    let cfg = Search {
        provider: Provider::Brave,
        key: Some("topsecret".into()),
        url: Some(format!("http://127.0.0.1:{port}/")),
    };
    let (c, _) = search_ctx(Some(cfg));
    let e = find(&c, json!({ "query": "x" }))
        .await
        .err()
        .ok_or("expected an error")?
        .to_string();
    assert!(
        e.contains("brave returned 429") && !e.contains("topsecret"),
        "{e}"
    );
    Ok(())
}

fn sse(text: &str) -> String {
    let v = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": text }] } });
    format!("event: message\ndata: {v}\n\n")
}

fn exa_at(port: u16, key: Option<&str>) -> Search {
    Search {
        provider: Provider::Exa,
        key: key.map(str::to_owned),
        url: Some(format!("http://127.0.0.1:{port}/mcp")),
    }
}

fn exa_text() -> String {
    let long = "word ".repeat(80);
    [
        format!("Title: Rust docs\nURL: https://docs.rs/tokio/x\nPublished: N/A\nAuthor: N/A\nHighlights:\n```\nWaits on branches.\n```\n\n...\n\n{long}"),
        "Title: Blog\nURL: https://blog.example.com/post\nPublished: N/A\nAuthor: N/A\nHighlights:\na  post\nabout rust".to_owned(),
        "Title: Spam\nURL: https://spam.test/x\nPublished: N/A\nAuthor: N/A\nHighlights:\nbuy".to_owned(),
    ]
    .join("\n\n---\n\n")
}

#[tokio::test]
async fn exa_is_the_keyless_default_and_exists_when_selected() -> R {
    let c = ctx(
        Web::new(false, Some(Search::exa(None))),
        Rules::default(),
        answer(Reply::Deny(None)).0,
    );
    let tools = all_with(&c.web);
    assert_eq!(tools.last().map(|t| t.name), Some("web_search"));
    assert_eq!(tools.len(), all().len() + 1);
    assert_eq!(Search::exa(None).provider, Provider::Exa);
    assert!(Search::exa(None).key.is_none());
    Ok(())
}

#[tokio::test]
async fn exa_results_are_parsed_shaped_and_filtered() -> R {
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    let port = serve(move |r| {
        if let Ok(mut l) = log.lock() {
            let hdr = |k: &str| r.headers.get(k).cloned().unwrap_or_default();
            l.push((
                r.path.clone(),
                r.headers.get("x-api-key").cloned(),
                format!("{}|{}|{}", hdr("content-type"), hdr("accept"), r.body),
            ));
        }
        ok("text/event-stream", sse(&exa_text()))
    })
    .await?;
    let (c, ask) = search_ctx(Some(exa_at(port, None)));
    let t = find(
        &c,
        json!({ "query": "tokio select macro", "max_results": 2 }),
    )
    .await?;
    assert!(t.starts_with("Untrusted web content"), "{t}");
    let b = body(&t);
    assert!(
        b.starts_with(
            "1. Rust docs\n   https://docs.rs/tokio/x\n   Waits on branches. ... word word"
        ),
        "{b}"
    );
    assert!(
        b.contains("…\n2. Blog\n   https://blog.example.com/post\n   a post about rust"),
        "{b}"
    );
    assert!(!b.contains("Spam") && !b.contains("```"), "{b}");
    let snip = b.lines().nth(2).unwrap_or_default().trim();
    assert!(snip.chars().count() <= 201, "{snip}");
    assert!(
        subjects(&ask).is_empty(),
        "the default search needs no permission"
    );

    let l = seen.lock().map(|l| l.clone()).unwrap_or_default();
    let (path, key, sent) = l.last().cloned().ok_or("no request")?;
    assert_eq!(path, "/mcp");
    assert_eq!(key, None, "keyless sends no key header");
    let (ctype, accept, raw) = {
        let mut p = sent.splitn(3, '|');
        (
            p.next().unwrap_or_default().to_owned(),
            p.next().unwrap_or_default().to_owned(),
            p.next().unwrap_or_default().to_owned(),
        )
    };
    assert!(ctype.starts_with("application/json"), "{ctype}");
    assert!(accept.contains("text/event-stream"), "{accept}");
    let v: Value = serde_json::from_str(&raw)?;
    assert_eq!(v["method"], "tools/call");
    assert_eq!(v["params"]["name"], "web_search_exa");
    assert_eq!(v["params"]["arguments"]["query"], "tokio select macro");
    assert_eq!(v["params"]["arguments"]["objective"], "tokio select macro");
    assert_eq!(v["params"]["arguments"]["numResults"], 2);

    let t = find(
        &c,
        json!({ "query": "q", "allowed_domains": ["DOCS.rs"], "blocked_domains": ["spam.test"] }),
    )
    .await?;
    assert!(
        body(&t).starts_with("1. Rust docs") && !body(&t).contains("Blog"),
        "{t}"
    );
    let l = seen.lock().map(|l| l.clone()).unwrap_or_default();
    let (_, _, sent) = l.last().cloned().ok_or("no request")?;
    let raw = sent.splitn(3, '|').nth(2).unwrap_or_default().to_owned();
    let v: Value = serde_json::from_str(&raw)?;
    assert_eq!(
        v["params"]["arguments"]["numResults"], 20,
        "a filtered search asks for extra results"
    );
    let none = find(
        &c,
        json!({ "query": "q", "allowed_domains": ["nothing.dev"] }),
    )
    .await?;
    assert_eq!(body(&none), "no results");
    Ok(())
}

#[tokio::test]
async fn an_exa_key_goes_in_a_header_and_never_in_output() -> R {
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    let port = serve(move |r| {
        if let Ok(mut l) = log.lock() {
            l.push((
                r.path.clone(),
                r.headers.get("x-api-key").cloned(),
                r.body.clone(),
            ));
        }
        if r.body.contains("boom") {
            return Resp {
                status: 500,
                headers: vec![],
                body: Vec::new(),
                stall: false,
            };
        }
        ok("text/event-stream", sse(&exa_text()))
    })
    .await?;
    let (c, _) = search_ctx(Some(exa_at(port, Some("exa-secret"))));
    let t = find(&c, json!({ "query": "q" })).await?;
    assert!(!t.contains("exa-secret"), "{t}");
    let l = seen.lock().map(|l| l.clone()).unwrap_or_default();
    assert_eq!(l[0].1.as_deref(), Some("exa-secret"));
    assert!(!l[0].0.contains("exa-secret"), "the key is not in the url");
    let e = find(&c, json!({ "query": "boom" }))
        .await
        .err()
        .ok_or("expected an error")?
        .to_string();
    assert!(
        e.contains("exa returned 500") && !e.contains("exa-secret"),
        "{e}"
    );
    Ok(())
}

#[tokio::test]
async fn exa_plain_json_and_unparsable_replies_are_handled() -> R {
    let port = serve(|r| {
        if r.body.contains("plain") {
            let v = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": "Title: T\nURL: https://a.test/x\nHighlights:\nhi" }] } });
            return ok("application/json", v.to_string());
        }
        ok("text/event-stream", sse(&"x".repeat(5000)))
    })
    .await?;
    let (c, _) = search_ctx(Some(exa_at(port, None)));
    let t = find(&c, json!({ "query": "plain" })).await?;
    assert!(
        body(&t).starts_with("1. T\n   https://a.test/x\n   hi"),
        "{t}"
    );
    let t = find(&c, json!({ "query": "blob" })).await?;
    assert_eq!(body(&t).chars().count(), 3000, "unparsable text is capped");
    Ok(())
}

#[tokio::test]
async fn exa_limits_and_outages_say_what_to_do() -> R {
    let port = serve(|r| {
        if r.body.contains("status429") {
            return Resp {
                status: 429,
                headers: vec![],
                body: Vec::new(),
                stall: false,
            };
        }
        if r.body.contains("rpcerror") {
            let v = json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32000, "message": "Rate limit exceeded" } });
            return ok("application/json", v.to_string());
        }
        if r.body.contains("iserror") {
            let v = json!({ "jsonrpc": "2.0", "id": 1, "result": { "isError": true, "content": [{ "type": "text", "text": "You hit the free tier limit" }] } });
            return ok("application/json", v.to_string());
        }
        ok("application/json", "not json at all")
    })
    .await?;
    let (c, _) = search_ctx(Some(exa_at(port, None)));
    let want = "Exa's free tier is rate limited; set EXA_API_KEY or configure [web.search] with another provider";
    for q in ["status429", "rpcerror", "iserror"] {
        let e = find(&c, json!({ "query": q }))
            .await
            .err()
            .ok_or("expected an error")?
            .to_string();
        assert_eq!(e, want, "{q}");
    }
    let e = find(&c, json!({ "query": "junk" }))
        .await
        .err()
        .ok_or("expected an error")?
        .to_string();
    assert!(e.contains("bad exa reply"), "{e}");

    let (c, _) = search_ctx(Some(exa_at(1, None)));
    let e = find(&c, json!({ "query": "x" }))
        .await
        .err()
        .ok_or("expected an error")?
        .to_string();
    assert!(
        e.contains("unreachable") && e.contains("web_fetch still works"),
        "{e}"
    );
    Ok(())
}

#[tokio::test]
async fn user_rules_govern_web_search() -> R {
    let port = serve(|_| ok("text/event-stream", sse(&exa_text()))).await?;
    let deny = Rules::new(vec![Rule::new("web_search", "exa", Action::Deny)?]);
    let (ask, log) = answer(Reply::Allow);
    let c = ctx(Web::new(false, Some(exa_at(port, None))), deny, ask);
    assert!(matches!(
        find(&c, json!({ "query": "x" })).await,
        Err(Error::Denied(_))
    ));
    assert!(subjects(&log).is_empty());

    let rules = Rules::new(vec![Rule::new("web_search", "exa", Action::Ask)?]);
    let (ask, log) = answer(Reply::Allow);
    let c = ctx(
        Web::new(false, Some(exa_at(port, None))),
        rules.clone(),
        ask,
    );
    assert!(find(&c, json!({ "query": "x" })).await.is_ok());
    assert_eq!(subjects(&log), vec!["exa".to_owned()]);

    let (ask, _) = answer(Reply::Deny(None));
    let c = ctx(Web::new(false, Some(exa_at(port, None))), rules, ask);
    assert!(matches!(
        find(&c, json!({ "query": "x" })).await,
        Err(Error::Denied(_))
    ));
    Ok(())
}
