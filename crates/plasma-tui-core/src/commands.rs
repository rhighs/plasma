//! The command manifest: every slash command, its aliases, group, key and
//! description. Slash completion, the palette, the help sheet and the slash
//! table in `docs/cheatsheet.md` are all derived from [`COMMANDS`].

use crate::app::Unsupported;
use crate::fuzzy;
use plasma_protocol::client::{self, OperationSpec};

/// Where a command is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The client handles it, with or without a server call.
    Client,
    /// The server's command catalogue runs it as a prompt template.
    Server,
}

/// The help sheet and cheatsheet section a command belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    App,
    Session,
    Conversation,
    Model,
    Tools,
    Workflow,
}

impl Group {
    pub const ALL: [Group; 6] = [
        Group::App,
        Group::Session,
        Group::Conversation,
        Group::Model,
        Group::Tools,
        Group::Workflow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Session => "session",
            Self::Conversation => "conversation",
            Self::Model => "model and agent",
            Self::Tools => "tools and integrations",
            Self::Workflow => "workflows",
        }
    }
}

/// One slash command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub group: Group,
    /// The `[tui.keybinds]` id whose chord also runs this command.
    pub keybind: Option<&'static str>,
    /// The client's default chord for `keybind`.
    pub chord: Option<&'static str>,
    /// The argument hint, empty when the command takes none.
    pub args: &'static str,
    pub description: &'static str,
    pub scope: Scope,
}

const fn client(
    name: &'static str,
    aliases: &'static [&'static str],
    group: Group,
    args: &'static str,
    description: &'static str,
) -> CommandSpec {
    CommandSpec {
        name,
        aliases,
        group,
        keybind: None,
        chord: None,
        args,
        description,
        scope: Scope::Client,
    }
}

const fn bound(spec: CommandSpec, keybind: &'static str, chord: &'static str) -> CommandSpec {
    CommandSpec {
        keybind: Some(keybind),
        chord: Some(chord),
        ..spec
    }
}

const fn server(spec: CommandSpec) -> CommandSpec {
    CommandSpec {
        scope: Scope::Server,
        ..spec
    }
}

/// Every slash command, in help order.
pub const COMMANDS: &[CommandSpec] = &[
    client(
        "delivery",
        &[],
        Group::Conversation,
        "[steer|queue]",
        "choose delivery for future prompts",
    ),
    client(
        "pending",
        &[],
        Group::Conversation,
        "",
        "show pending prompt details",
    ),
    bound(
        client("help", &[], Group::App, "", "show every command and key"),
        "help.show",
        "ctrl+g",
    ),
    client("exit", &["quit", "q"], Group::App, "", "quit the client"),
    client(
        "search",
        &[],
        Group::Session,
        "",
        "search retained history in a read-only view",
    ),
    client(
        "settings",
        &[],
        Group::App,
        "",
        "client settings, saved to state.toml",
    ),
    client(
        "theme",
        &["themes"],
        Group::App,
        "[auto|truecolor|256|16|mono]",
        "pick the colour tier",
    ),
    client(
        "mode",
        &[],
        Group::App,
        "[fullscreen|inline]",
        "switch between the fullscreen and the inline screen",
    ),
    client(
        "fullscreen",
        &[],
        Group::App,
        "",
        "draw on the alternate screen with a scrollable transcript",
    ),
    client(
        "inline",
        &[],
        Group::App,
        "",
        "draw an inline viewport under the terminal's scrollback",
    ),
    client(
        "latest",
        &[],
        Group::Conversation,
        "",
        "jump to latest output (End)",
    ),
    client(
        "new",
        &[],
        Group::Session,
        "",
        "start a new session with the next prompt, keeping the model and agent",
    ),
    client(
        "clear",
        &["reset"],
        Group::Session,
        "",
        "like /new, and clear the screen",
    ),
    bound(
        client(
            "sessions",
            &["resume", "continue"],
            Group::Session,
            "",
            "switch to a session in any directory; tab limits the list to this one",
        ),
        "session.list",
        "ctrl+s",
    ),
    client(
        "rename",
        &[],
        Group::Session,
        "[title]",
        "rename the session; without a title the server writes one",
    ),
    client(
        "fork",
        &[],
        Group::Session,
        "",
        "copy the session into a new one and switch to it",
    ),
    client(
        "export",
        &[],
        Group::Session,
        "[md|json]",
        "write the transcript to a file in the temporary directory",
    ),
    client(
        "cd",
        &[],
        Group::Session,
        "<directory>",
        "move the session to another directory; before a session, switch the location",
    ),
    client(
        "save-agent",
        &[],
        Group::Session,
        "<id>",
        "save the session's agent to the project under the given id",
    ),
    client(
        "save-agent-global",
        &[],
        Group::Session,
        "<id>",
        "save the session's agent to the global configuration under the given id",
    ),
    bound(
        client(
            "tasks",
            &["subagents"],
            Group::Session,
            "",
            "open a child session: a task, subagent or teammate",
        ),
        "agents.focus",
        "ctrl+a",
    ),
    client(
        "goal",
        &[],
        Group::Conversation,
        "[text|status|clear|pause|resume]",
        "show, set, clear, pause or resume the session goal",
    ),
    client(
        "btw",
        &[],
        Group::Conversation,
        "<question>",
        "ask a side question; the answer is not added to the session",
    ),
    client(
        "undo",
        &["revert"],
        Group::Conversation,
        "",
        "take back the last prompt and put its text in the draft",
    ),
    client(
        "redo",
        &[],
        Group::Conversation,
        "",
        "drop the staged undo and restore the history",
    ),
    client(
        "context",
        &[],
        Group::Conversation,
        "",
        "show what the next request carries, by category",
    ),
    client(
        "diff",
        &[],
        Group::Conversation,
        "",
        "list the files the session changed",
    ),
    client(
        "compact",
        &[],
        Group::Conversation,
        "",
        "summarise the history to free context",
    ),
    client(
        "retry",
        &[],
        Group::Conversation,
        "",
        "retry a step that is waiting out its backoff now",
    ),
    server(client(
        "review",
        &[],
        Group::Conversation,
        "[commit|branch|pr]",
        "review changes; defaults to uncommitted changes",
    )),
    server(client(
        "init",
        &[],
        Group::Conversation,
        "",
        "guided AGENTS.md setup",
    )),
    bound(
        client(
            "models",
            &["model"],
            Group::Model,
            "[provider/model]",
            "switch the session's model",
        ),
        "model.list",
        "ctrl+t",
    ),
    client(
        "effort",
        &[],
        Group::Model,
        "[level]",
        "pick the reasoning effort for the session's model",
    ),
    client(
        "fast",
        &[],
        Group::Model,
        "[on|off]",
        "use the GPT priority tier for the session: faster, costs more; toggles without an argument",
    ),
    client(
        "agents",
        &["agent"],
        Group::Model,
        "[name]",
        "switch the session's primary agent",
    ),
    client(
        "skills",
        &[],
        Group::Tools,
        "",
        "browse skills; enter starts its /name in the draft",
    ),
    client(
        "update-capsules",
        &[],
        Group::Tools,
        "",
        "fetch every skill capsule from its source again",
    ),
    client(
        "inspect",
        &[],
        Group::Tools,
        "",
        "inspect session usage, context and integrations",
    ),
    client(
        "mcp",
        &["mcps"],
        Group::Tools,
        "[add|import|remove|login|logout <name>]",
        "MCP servers: enter connects or disconnects, a adds, e edits, d deletes, i imports, l logs in, x logs out",
    ),
    client(
        "stem",
        &["stems"],
        Group::Tools,
        "[new]",
        "stems: scheduled agents; enter opens the latest run, n germinates, r runs, p pauses, m sets the model, d deletes",
    ),
    client(
        "aclp",
        &[],
        Group::Tools,
        "[add|remove <name>|enable|disable|test <name>|recent]",
        "ACLP servers: a adds, d deletes, t tests, e toggles, enter shows what one did this session",
    ),
    client(
        "connect",
        &["login"],
        Group::Tools,
        "[provider [key|code]]",
        "log in to a provider: ChatGPT, an API key or a custom OpenAI-compatible URL",
    ),
    client(
        "status",
        &[],
        Group::Tools,
        "",
        "show the server version and the MCP servers' state",
    ),
    bound(
        client(
            "workflows",
            &[],
            Group::Workflow,
            "",
            "workflow runs across sessions and launchable definitions",
        ),
        "workflow.list",
        "ctrl+w",
    ),
    client(
        "approvals",
        &[],
        Group::Workflow,
        "",
        "saved workflow launch approvals",
    ),
    client(
        "ultracode",
        &[],
        Group::Workflow,
        "[on|off]",
        "plan every substantive task of the session as a dynamic workflow; toggles without an argument",
    ),
];

/// The command a name or alias names.
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS
        .iter()
        .find(|spec| spec.name == name || spec.aliases.contains(&name))
}

/// Whether the server answers what a command needs. A command whose every
/// operation is unsupported is hidden and refused with one notice. `/undo` is
/// not listed: it still cancels a queued prompt.
pub fn available(unsupported: Unsupported, name: &str) -> bool {
    let operations: &[&OperationSpec] = match name {
        "fork" => &[&client::SESSION_FORK],
        "export" => &[&client::SESSION_EXPORT],
        "redo" => &[&client::SESSION_REVERT_CLEAR],
        "compact" => &[&client::SESSION_COMPACT],
        "btw" => &[&client::SESSION_GENERATE],
        "context" => &[&client::SESSION_CONTEXT],
        "skills" => &[&client::SKILL_LIST],
        "update-capsules" => &[&client::CAPSULE_UPDATE],
        "mcp" => &[&client::MCP_LIST],
        "aclp" => &[&client::ACLP_LIST],
        "stem" => &[&client::STEM_LIST],
        "connect" => &[&client::INTEGRATION_LIST],
        "save-agent" | "save-agent-global" => &[&client::AGENT_SAVE],
        "review" | "init" => &[&client::SESSION_COMMAND],
        _ => &[],
    };
    operations.is_empty() || operations.iter().any(|op| !unsupported.blocks(op.id))
}

/// Every name and alias of the manifest.
pub fn names() -> impl Iterator<Item = &'static str> {
    COMMANDS
        .iter()
        .flat_map(|spec| std::iter::once(spec.name).chain(spec.aliases.iter().copied()))
}

/// The closest known name to a mistyped one: the best fuzzy match, else the
/// nearest name within two edits. `None` when nothing is close.
pub fn suggest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let known: Vec<&str> = known.into_iter().collect();
    let fuzzy = fuzzy::filter(known.clone(), name, |item| item);
    if let Some(best) = fuzzy.first() {
        return Some(best);
    }
    let needle = name.to_lowercase();
    known
        .into_iter()
        .map(|item| (distance(&needle, &item.to_lowercase()), item))
        .filter(|(edits, item)| *edits <= 2 && *edits < item.chars().count())
        .min_by_key(|(edits, _)| *edits)
        .map(|(_, item)| item)
}

/// Optimal string alignment distance: insertions, deletions, substitutions
/// and adjacent transpositions each cost one.
fn distance(left: &str, right: &str) -> usize {
    let a: Vec<char> = left.chars().collect();
    let b: Vec<char> = right.chars().collect();
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[a.len()][b.len()]
}

/// The slash-command section of `docs/cheatsheet.md`, generated from the
/// manifest so the page cannot drift from the client.
pub fn cheatsheet() -> String {
    let mut out = String::new();
    for group in Group::ALL {
        out.push_str(&format!("### {}\n\n", capitalise(group.label())));
        out.push_str("| Command | Aliases | Key | Source | What it does |\n");
        out.push_str("|---|---|---|---|---|\n");
        for spec in COMMANDS.iter().filter(|spec| spec.group == group) {
            let usage = if spec.args.is_empty() {
                format!("`/{}`", spec.name)
            } else {
                format!("`/{} {}`", spec.name, spec.args.replace('|', "\\|"))
            };
            let aliases = spec
                .aliases
                .iter()
                .map(|alias| format!("`/{alias}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let chord = spec
                .chord
                .map(|chord| format!("`{chord}`"))
                .unwrap_or_default();
            let source = match spec.scope {
                Scope::Client => "client",
                Scope::Server => "server",
            };
            out.push_str(&format!(
                "| {usage} | {aliases} | {chord} | {source} | {}. |\n",
                capitalise(spec.description)
            ));
        }
        out.push('\n');
    }
    out
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
