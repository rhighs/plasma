use crate::paint::Paint;
use crate::{acp, keys, mcp, run, serve, update};

const WIDTH: usize = 80;
const COL: usize = 26;
const HELP: (&str, &str) = ("-h, --help", "Print help");
const MODEL: (&str, &str) = (
    "--model <provider>/<model>",
    "Model, optionally with #effort",
);

type Rows = &'static [(&'static str, &'static str)];

struct Page {
    usage: Vec<&'static str>,
    about: &'static str,
    sections: &'static [(&'static str, Rows)],
    example: Option<&'static str>,
}

const TOP: &[(&str, Rows)] = &[
    (
        "Start",
        &[
            ("plasma", "Open the TUI in this directory"),
            ("-c, --continue", "Continue the last session"),
            ("-s, --session <id>", "Continue a specific session"),
            ("--inline", "Draw inline instead of the alternate screen"),
        ],
    ),
    (
        "Run",
        &[
            ("run", "Run one prompt without the TUI"),
            ("sandbox", "Open a private Docker workspace"),
            ("ask", "Print only the final reply to one prompt"),
            (
                "acp",
                "Run an Agent Client Protocol (ACP v2) server on stdio",
            ),
            ("serve", "Serve your model providers over a local HTTP API"),
        ],
    ),
    (
        "Inspect",
        &[("doctor", "Show version, paths and providers")],
    ),
    (
        "Configure",
        &[
            ("init", "Create .plasma/config.toml in this directory"),
            ("config", "Show or change settings"),
            ("login", "Log in to a provider"),
            ("logout", "Remove a provider login"),
            ("mcp", "Manage MCP servers"),
            ("update", "Update plasma on stable or dev channel"),
        ],
    ),
    (
        "Options",
        &[
            (
                "--model <provider>/<model>",
                "Pick the model (run, ask, acp, serve)",
            ),
            HELP,
            ("-V, --version", "Print the version"),
        ],
    ),
];

const FOOT: &str = "Run `plasma <command> --help` for a command's options.";

fn page(name: &str) -> Option<Page> {
    Some(match name {
        "run" => Page {
            usage: vec![run::USAGE, "plasma run -c|-s <id> [<prompt>... | -]"],
            about: "Run one prompt without the TUI in this process. The answer streams to stdout. Look for `plasma -s <id>` on stderr to resume; an error may follow it. Exits 0, or 1 when the last turn failed.",
            sections: &[(
                "Options",
                &[
                    MODEL,
                    ("--dir <path>", "Directory the session runs in"),
                    (
                        "-w, --worktree[=<name>]",
                        "Run in a new detached git worktree",
                    ),
                    ("--archived", "Hide the session from the session list"),
                    ("-c, --continue", "Continue the last session"),
                    ("-s, --session <id>", "Continue a specific session"),
                    ("--json", "Print every event as one JSON line"),
                    HELP,
                ],
            )],
            example: Some("plasma run --model openai/gpt-5 \"summarize this repo\""),
        },
        "sandbox" => Page {
            usage: vec![
                "plasma sandbox [--temp] [options]",
                "plasma sandbox list",
                "plasma sandbox status|resume|diff|apply|discard <id>",
            ],
            about: "Start a Docker workspace from any directory. Inside a Git worktree, copy tracked files under the current directory; elsewhere, including home, start empty. Configured MCP tools are available to the model. HTTP MCP runs on the host; stdio commands must be installed in the image and run in /workspace without a host working directory or configured environment variables.",
            sections: &[(
                "Options",
                &[
                    (
                        "--context <name>",
                        "Docker context (default: active context)",
                    ),
                    (
                        "--image <ref>",
                        "Override sandbox.image for this new workspace",
                    ),
                    (
                        "--network none|default",
                        "Container network (default: default); provider calls stay on the host",
                    ),
                    (
                        "--no-net",
                        "Alias for --network none; does not block host HTTP MCP",
                    ),
                    (
                        "--no-mcp",
                        "Disable all MCP tools without changing the container network",
                    ),
                    ("--temp", "Discard the workspace and its changes on exit"),
                    ("--include <path>", "Also copy a selected untracked file"),
                    ("-y, --yes", "Skip confirmation on apply or discard"),
                    HELP,
                ],
            )],
            example: Some("plasma sandbox --network none"),
        },
        "ask" => Page {
            usage: vec!["plasma ask [options] <prompt>... | -"],
            about: "Like run in an archived session, but print only the final reply to stdout and nothing else.",
            sections: &[(
                "Options",
                &[
                    MODEL,
                    ("--dir <path>", "Directory the session runs in"),
                    ("--max-chars <n>", "Ask for a reply under n characters"),
                    (
                        "--json-schema <s>",
                        "JSON or file path of a schema the reply must match",
                    ),
                    ("--mcp", "Connect MCP servers (off for ask by default)"),
                    HELP,
                ],
            )],
            example: Some("plasma ask --max-chars 200 \"what does this project do?\""),
        },
        "acp" => Page {
            usage: vec![acp::USAGE],
            about: "Run a foreground Agent Client Protocol (ACP v2) server over stdin/stdout for editors such as Zed. Runs the kernel in-process and stops when the client closes stdio.",
            sections: &[(
                "Options",
                &[
                    ("--dir <path>", "Directory to load .plasma config from"),
                    MODEL,
                    HELP,
                ],
            )],
            example: Some("plasma acp --model anthropic/claude-sonnet-4-6"),
        },
        "serve" => Page {
            usage: vec![serve::USAGE],
            about: "Run a foreground local gateway that exposes your configured model providers and logins through one standard API: OpenAI chat completions (default), Anthropic messages or OpenAI responses. It only forwards model calls: no agent loop, no tools and no stored sessions. Binds to loopback; any other address needs --key or PLASMA_GATEWAY_KEY.",
            sections: &[(
                "Options",
                &[
                    (
                        "--api <name>",
                        "openai-chat (default), anthropic or openai-responses",
                    ),
                    ("--host <addr>", "Address to bind (default 127.0.0.1)"),
                    ("--port <n>", "Port to listen on (default 8787)"),
                    (
                        "--key <token>",
                        "Require this API key (or set PLASMA_GATEWAY_KEY)",
                    ),
                    ("--dir <path>", "Directory to load .plasma config from"),
                    (
                        "--model <provider>/<model>",
                        "Default model when a request names none (optionally #effort)",
                    ),
                    HELP,
                ],
            )],
            example: Some("plasma serve --api anthropic --port 8787"),
        },
        "doctor" => Page {
            usage: vec!["plasma doctor"],
            about: "Print version, paths, providers and their credential state, the default model and the first-request token estimate.",
            sections: &[("Options", &[HELP])],
            example: None,
        },
        "init" => Page {
            usage: vec!["plasma init"],
            about: "Create .plasma/config.toml in the current directory.",
            sections: &[("Options", &[HELP])],
            example: None,
        },
        "config" => Page {
            usage: vec!["plasma config [--prompt]", keys::USAGE],
            about: "Show the effective settings, or read and change a key in ~/.plasma/config.toml in place. Keys: model, image_model, effort, web.allow_private, web.search.provider, web.search.key_env, web.search.url, update.channel, sandbox.image, resources.enabled, resources.{host,sandbox}.{memory,cpu,max_processes}, resources.command.{memory,cpu}.",
            sections: &[
                (
                    "Commands",
                    &[
                        ("get <key>", "Print a key"),
                        ("set <key> <value>", "Change a key"),
                        ("unset <key>", "Remove a key"),
                        ("path", "Print the config path"),
                    ],
                ),
                (
                    "Options",
                    &[("--prompt", "Show the effective prompt"), HELP],
                ),
            ],
            example: Some("plasma config set model openai/gpt-5"),
        },
        "login" => Page {
            usage: vec!["plasma login chatgpt|anthropic|<provider> [--key]"],
            about: "Log in with a ChatGPT or Claude subscription (OAuth), or store an API key for a provider (use --key to store an API key for anthropic).",
            sections: &[(
                "Options",
                &[("--key", "Store an API key instead of OAuth"), HELP],
            )],
            example: Some("plasma login openrouter"),
        },
        "logout" => Page {
            usage: vec!["plasma logout chatgpt|anthropic|<provider>"],
            about: "Remove a stored OAuth token or provider API key.",
            sections: &[("Options", &[HELP])],
            example: None,
        },
        "mcp" => Page {
            usage: vec![mcp::USAGE],
            about: "Manage MCP servers in config.toml. Changes apply on the next launch.",
            sections: &[
                (
                    "Commands",
                    &[
                        ("list [--json]", "List servers"),
                        ("add <name>", "Add a server by --url or --command"),
                        ("remove <name>", "Remove a server"),
                        ("enable|disable <name>", "Turn a server on or off"),
                        ("test <name>", "Connect and print the tool count"),
                        ("login|logout <name>", "Log in to or out of a remote server"),
                    ],
                ),
                (
                    "Options",
                    &[
                        ("--global, --project", "Config layer to write"),
                        ("--tools a,b", "Allowed tools"),
                        ("--timeout-s <n>", "Call timeout in seconds"),
                        HELP,
                    ],
                ),
            ],
            example: Some("plasma mcp add docs --url https://example.com/mcp"),
        },
        "update" => Page {
            usage: vec![update::USAGE],
            about: "Update plasma from prebuilt releases or a local git checkout. The stable channel tracks tagged vX.Y.Z releases; dev tracks rolling builds from main. Defaults to [update].channel in ~/.plasma/config.toml, or matches the running build.",
            sections: &[(
                "Options",
                &[
                    ("-c, --channel <ch>", "Release channel (stable or dev)"),
                    ("--check", "Check for updates without installing"),
                    ("--source <dir>", "Build and install from a git checkout"),
                    HELP,
                ],
            )],
            example: Some("plasma update --channel dev"),
        },
        _ => return None,
    })
}

fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in s.split_whitespace() {
        match out.last_mut() {
            Some(l) if l.len() + 1 + w.len() <= width => {
                l.push(' ');
                l.push_str(w);
            }
            _ => out.push(w.to_owned()),
        }
    }
    out
}

fn rows(out: &mut String, p: Paint, rows: Rows) {
    for (l, d) in rows {
        let pad = " ".repeat(COL.saturating_sub(l.len() + 2).max(1));
        let mut it = wrap(d, WIDTH - COL).into_iter();
        out.push_str(&format!(
            "  {}{pad}{}\n",
            p.bold(l),
            it.next().unwrap_or_default()
        ));
        for x in it {
            out.push_str(&format!("{}{x}\n", " ".repeat(COL)));
        }
    }
}

fn section(out: &mut String, p: Paint, title: &str, r: Rows) {
    out.push_str(&format!("\n{}\n", p.bold(&format!("{title}:"))));
    rows(out, p, r);
}

fn top(p: Paint, ver: &str) -> String {
    let mut out = format!("plasma {ver}\nan all-Rust, TUI-first coding agent\n");
    out.push_str(&format!(
        "\n{}\n  plasma [options]\n  plasma <command> [args]\n",
        p.bold("Usage:")
    ));
    for (t, r) in TOP {
        section(&mut out, p, t, r);
    }
    out.push_str(&format!("\n{FOOT}\n"));
    out
}

fn command(p: Paint, pg: &Page) -> String {
    let mut out = format!("{}\n", p.bold("Usage:"));
    for u in &pg.usage {
        let u = u.strip_prefix("usage: ").unwrap_or(u);
        let u = u.strip_prefix("plasma ").unwrap_or(u);
        out.push_str(&format!("  plasma {u}\n"));
    }
    out.push('\n');
    for l in wrap(pg.about, WIDTH) {
        out.push_str(&format!("{l}\n"));
    }
    for (t, r) in pg.sections {
        section(&mut out, p, t, r);
    }
    if let Some(e) = pg.example {
        out.push_str(&format!("\n{}\n  {e}\n", p.bold("Example:")));
    }
    out
}

fn takes_value(cmd: Option<&str>, flag: &str) -> bool {
    match cmd {
        Some("run" | "ask") => matches!(
            flag,
            "--model" | "--dir" | "-s" | "--session" | "--max-chars" | "--json-schema"
        ),
        Some("sandbox") => matches!(flag, "--context" | "--image" | "--network" | "--include"),
        Some("acp") => matches!(flag, "--dir" | "--model"),
        Some("serve") => matches!(
            flag,
            "--api" | "--host" | "--port" | "--key" | "--dir" | "--model"
        ),
        Some("update") => matches!(flag, "-c" | "--channel" | "--source"),
        Some("mcp") => matches!(
            flag,
            "--url"
                | "--command"
                | "--arg"
                | "--tools"
                | "--timeout-s"
                | "--header"
                | "--env"
                | "--from"
        ),
        None => matches!(flag, "-s" | "--session"),
        _ => false,
    }
}

fn has_help_flag(cmd: Option<&str>, args: &[String]) -> bool {
    let stop_at_positional = matches!(cmd, Some("run" | "ask"));
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        let s = arg.as_str();
        if s == "--" {
            break;
        }
        if matches!(s, "--help" | "-h") {
            return true;
        }
        if !s.contains('=') && takes_value(cmd, s) {
            skip_next = true;
            continue;
        }
        if stop_at_positional && (s == "-" || !s.starts_with('-')) {
            break;
        }
    }
    false
}

const COMMANDS: [&str; 12] = [
    "run", "sandbox", "ask", "acp", "serve", "doctor", "init", "config", "login", "logout", "mcp",
    "update",
];

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(x != *y))
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn suggest(c: &str) -> String {
    COMMANDS
        .iter()
        .map(|k| (distance(c, k), k))
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| format!("; did you mean `{k}`?"))
        .unwrap_or_default()
}

pub fn request(args: &[String], ver: &str) -> Option<Result<String, String>> {
    let p = Paint::stdout();
    let a = |i: usize| args.get(i).map(String::as_str);
    match (a(0), a(1)) {
        (Some("--help" | "-h"), _) | (Some("help"), None | Some("--help" | "-h")) => {
            return Some(Ok(top(p, ver)));
        }
        (Some("help"), Some(c)) => {
            return Some(page(c).map(|pg| command(p, &pg)).ok_or_else(|| {
                format!("unknown help topic `{c}`{}; see plasma --help", suggest(c))
            }));
        }
        _ => {}
    }
    if let Some(first) = args.first().map(String::as_str) {
        if let Some(pg) = page(first) {
            if has_help_flag(Some(first), &args[1..]) {
                return Some(Ok(command(p, &pg)));
            }
        } else if has_help_flag(None, args) {
            if !first.starts_with('-') {
                return Some(Err(format!(
                    "unknown command `{first}`{}; see plasma --help",
                    suggest(first)
                )));
            }
            return Some(Ok(top(p, ver)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::request;

    fn a(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn help_does_not_hijack_prompts_or_flag_values() {
        assert!(request(&a(&["run", "--help"]), "0.2.0").is_some());
        assert!(request(&a(&["run", "-h"]), "0.2.0").is_some());
        assert!(request(&a(&["run", "explain", "-h", "flag"]), "0.2.0").is_none());
        assert!(request(&a(&["ask", "what", "does", "--help", "do"]), "0.2.0").is_none());
        assert!(request(&a(&["run", "--dir", "-h", "prompt"]), "0.2.0").is_none());
        assert!(request(&a(&["-s", "-h"]), "0.2.0").is_none());
        assert!(request(&a(&["update", "-c", "-h"]), "0.2.0").is_none());
        assert!(request(&a(&["mcp", "--cwd", "-h"]), "0.2.0").is_some());
        for cmd in [
            "run", "sandbox", "ask", "acp", "serve", "doctor", "init", "config", "login", "logout",
            "mcp", "update",
        ] {
            let long = request(&a(&[cmd, "--help"]), "0.2.0");
            assert_eq!(request(&a(&[cmd, "-h"]), "0.2.0"), long, "{cmd} -h");
            assert_eq!(request(&a(&["help", cmd]), "0.2.0"), long, "help {cmd}");
        }
    }

    #[test]
    fn unknown_commands_with_help_error_and_suggest() {
        let Some(Err(e)) = request(&a(&["confug", "--help"]), "0.2.0") else {
            panic!("confug --help did not fail");
        };
        assert!(e.contains("unknown command `confug`"), "{e}");
        assert!(e.contains("did you mean `config`?"), "{e}");
        let Some(Err(e)) = request(&a(&["help", "updaet"]), "0.2.0") else {
            panic!("help updaet did not fail");
        };
        assert!(e.contains("did you mean `update`?"), "{e}");
        let Some(Err(e)) = request(&a(&["zzzzzz", "-h"]), "0.2.0") else {
            panic!("zzzzzz -h did not fail");
        };
        assert!(!e.contains("did you mean"), "{e}");
        assert!(matches!(
            request(&a(&["-c", "--help"]), "0.2.0"),
            Some(Ok(_))
        ));
        assert!(matches!(
            request(&a(&["run", "--help"]), "0.2.0"),
            Some(Ok(_))
        ));
    }
}
