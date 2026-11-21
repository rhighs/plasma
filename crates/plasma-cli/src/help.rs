use crate::paint::Paint;
use crate::{aclp, incident, keys, mcp, profile, run, service, stem, update};

const WIDTH: usize = 80;
const COL: usize = 26;
const HELP: (&str, &str) = ("-h, --help", "Print help");
const YOLO: (&str, &str) = ("--yolo", "Approve permission asks automatically");
const MODEL: (&str, &str) = ("--model <cell>/<model>", "Model, optionally with #effort");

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
            ("ask", "Print only the final reply to one prompt"),
        ],
    ),
    (
        "Server",
        &[
            ("serve", "Run the server in the foreground"),
            ("stop", "Stop the background server"),
            ("service", "Install or remove the managed service"),
            ("doctor", "Show versions, server, paths and cells"),
        ],
    ),
    (
        "Inspect",
        &[
            ("sessions", "List past sessions"),
            ("trace", "Show one session's steps and tool calls"),
            ("insights", "Show where tokens were wasted"),
            ("incident", "Save a metadata-only incident snapshot"),
            ("profile", "Measure latencies on a temporary stack"),
        ],
    ),
    (
        "Configure",
        &[
            ("init", "Create the user config"),
            ("trust", "Trust this project's .plasma config"),
            ("config", "Show or change settings"),
            ("login", "Log in to a provider"),
            ("logout", "Remove a provider login"),
            ("mcp", "Manage MCP servers"),
            ("aclp", "Manage ACLP servers"),
            ("stem", "Manage stems"),
        ],
    ),
    (
        "Maintain",
        &[("update", "Install the latest development commit")],
    ),
    (
        "Options",
        &[
            YOLO,
            ("--model <cell>/<model>", "Pick the model (run, ask)"),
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
            about: "Run one prompt without the TUI against the background server, started when none runs. The answer streams to stdout; the last stderr line is `plasma -s <id>`. Exits 0, or 1 when the last turn failed.",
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
                    YOLO,
                    HELP,
                ],
            )],
            example: Some("plasma run --model openai/gpt-5 \"summarize this repo\""),
        },
        "ask" => Page {
            usage: vec!["plasma ask [options] <prompt>... | -"],
            about: "Like run in an archived session, but print only the final reply to stdout and nothing else.",
            sections: &[(
                "Options",
                &[
                    MODEL,
                    ("--max-chars <n>", "Ask for a reply under n characters"),
                    (
                        "--json-schema <s>",
                        "JSON or file path of a schema the reply must match",
                    ),
                    YOLO,
                    HELP,
                ],
            )],
            example: Some("plasma ask --max-chars 200 \"what does serve do?\""),
        },
        "serve" => Page {
            usage: vec!["plasma serve [--port <n>] [--yolo]"],
            about: "Run the server in the foreground without the TUI. It ends on ctrl+c or SIGTERM, never because clients disconnect.",
            sections: &[(
                "Options",
                &[("--port <n>", "Port to listen on"), YOLO, HELP],
            )],
            example: None,
        },
        "stop" => Page {
            usage: vec!["plasma stop [--force]"],
            about: "Stop the background server, which stops every session it runs. Says `no server running` when there is none.",
            sections: &[(
                "Options",
                &[("--force", "Send SIGKILL to the registered server"), HELP],
            )],
            example: None,
        },
        "service" => Page {
            usage: vec![service::USAGE],
            about: "Install, remove or inspect the service that keeps the server running.",
            sections: &[
                (
                    "Commands",
                    &[
                        ("install", "Install the service"),
                        ("uninstall", "Remove the service"),
                        ("status", "Show the service state"),
                    ],
                ),
                (
                    "Options",
                    &[
                        ("--dir <path>", "Write or remove only the files there"),
                        HELP,
                    ],
                ),
            ],
            example: Some("plasma service install --dir ./svc"),
        },
        "doctor" => Page {
            usage: vec!["plasma doctor"],
            about: "Print versions, the server state, paths, cells and their credential state, the default model, rule count and the first-request token estimate.",
            sections: &[("Options", &[HELP])],
            example: None,
        },
        "sessions" => Page {
            usage: vec!["plasma sessions [--limit <n>] [--json]"],
            about: "List past sessions. Read-only, safe while plasma runs.",
            sections: &[(
                "Options",
                &[
                    ("--limit <n>", "Show at most n sessions"),
                    ("--json", "Print JSON"),
                    HELP,
                ],
            )],
            example: None,
        },
        "trace" => Page {
            usage: vec!["plasma trace <id|last> [--json]"],
            about: "Show one session's steps and tool calls. Takes a unique id prefix. Read-only.",
            sections: &[("Options", &[("--json", "Print JSON"), HELP])],
            example: Some("plasma trace last"),
        },
        "insights" => Page {
            usage: vec!["plasma insights [--since 7d] [--dir <path>] [--json]"],
            about: "Show where tokens were wasted. Read-only, safe while plasma runs.",
            sections: &[(
                "Options",
                &[
                    ("--since <age>", "Only sessions this recent, such as 7d"),
                    ("--dir <path>", "Only sessions from this directory"),
                    ("--json", "Print JSON"),
                    HELP,
                ],
            )],
            example: Some("plasma insights --since 7d"),
        },
        "incident" => Page {
            usage: vec![incident::USAGE],
            about: "Save a local, metadata-only incident snapshot without talking to the server. It never overwrites a file. Keep the bundle private.",
            sections: &[(
                "Options",
                &[("--output <new-file>", "File to create, mode 0600"), HELP],
            )],
            example: Some("plasma incident last --output ./incident.json"),
        },
        "profile" => Page {
            usage: vec![profile::USAGE],
            about: "Measure the latencies a user feels, against a temporary store, server and replay provider. It never opens your sessions or data directory.",
            sections: &[(
                "Options",
                &[
                    ("--samples <1-30>", "Samples to take, default 3"),
                    ("--json", "Print every sample in microseconds"),
                    HELP,
                ],
            )],
            example: Some("plasma profile --samples 5"),
        },
        "init" => Page {
            usage: vec!["plasma init"],
            about: "Create the user config in ~/.plasma.",
            sections: &[("Options", &[HELP])],
            example: None,
        },
        "trust" => Page {
            usage: vec!["plasma trust [--list]"],
            about: "Trust this project's .plasma config so it applies.",
            sections: &[("Options", &[("--list", "List trusted projects"), HELP])],
            example: None,
        },
        "config" => Page {
            usage: vec!["plasma config [--prompt]", keys::USAGE],
            about: "Show the effective settings, or read and change a key in ~/.plasma/config.toml in place. Keys: model, effort, yolo, web.allow_private, web.search.provider, web.search.key_env, web.search.url.",
            sections: &[
                (
                    "Commands",
                    &[
                        ("get <key>", "Print a key"),
                        ("set <key> <value>", "Change a key"),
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
            usage: vec!["plasma login chatgpt|<provider>"],
            about: "Log in with a ChatGPT subscription, or store an API key for a provider, read from stdin or typed without echo.",
            sections: &[("Options", &[HELP])],
            example: Some("plasma login openrouter"),
        },
        "logout" => Page {
            usage: vec!["plasma logout chatgpt|<provider>"],
            about: "Remove the ChatGPT token or a stored provider key.",
            sections: &[("Options", &[HELP])],
            example: None,
        },
        "mcp" => Page {
            usage: vec![mcp::USAGE],
            about: "Manage MCP servers in config.toml. A running server applies changes at once.",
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
                        ("import", "Import from codex, opencode, endurance"),
                        ("endurance [--person]", "Add this machine's Endurance"),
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
        "aclp" => Page {
            usage: vec![aclp::USAGE],
            about: "Manage ACLP servers in config.toml. A project's servers apply after `plasma trust`.",
            sections: &[
                (
                    "Commands",
                    &[
                        ("list [--json]", "List servers"),
                        ("add <name> <url>", "Add a server and register with it"),
                        ("endurance [--person]", "Add this machine's Endurance"),
                        ("remove <name>", "Remove a server"),
                        ("enable|disable <name>", "Turn a server on or off"),
                        ("test <name>", "Run the handshake, print latency"),
                    ],
                ),
                (
                    "Options",
                    &[
                        ("--event <e>", "Event to bind, repeatable"),
                        ("--delivery <mode>", "request or notification"),
                        ("--deadline-ms <n>", "Request deadline"),
                        ("--token-env <VAR>", "Bearer token from a variable"),
                        ("--token-file <path>", "Bearer token from a 0600 file"),
                        ("--global", "Write to ~/.plasma"),
                        HELP,
                    ],
                ),
            ],
            example: None,
        },
        "stem" => Page {
            usage: vec![stem::USAGE],
            about: "Manage stems.",
            sections: &[
                (
                    "Commands",
                    &[
                        ("list [--json]", "List stems"),
                        ("new", "Create a stem"),
                        ("run|logs <name>", "Run a stem or show its logs"),
                        ("pause|resume <name>", "Pause or resume a stem"),
                        ("edit <name>", "Edit a stem"),
                        ("rm <name> [-y]", "Remove a stem"),
                    ],
                ),
                ("Options", &[HELP]),
            ],
            example: None,
        },
        "update" => Page {
            usage: vec![update::USAGE],
            about: "Install the latest development commit from origin/main, then stop a managed server so its service restarts it on the new build.",
            sections: &[("Options", &[HELP])],
            example: None,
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

pub fn request(args: &[String], ver: &str) -> Option<String> {
    let p = Paint::stdout();
    let a = |i: usize| args.get(i).map(String::as_str);
    match (a(0), a(1)) {
        (Some("--help" | "-h"), _) | (Some("help"), None) => Some(top(p, ver)),
        (Some("help"), Some(c)) => Some(page(c).map_or_else(|| top(p, ver), |pg| command(p, &pg))),
        (Some(c), Some("--help" | "-h")) => {
            Some(page(c).map_or_else(|| top(p, ver), |pg| command(p, &pg)))
        }
        _ => None,
    }
}
