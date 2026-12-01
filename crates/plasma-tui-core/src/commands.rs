//! The command manifest: every slash command, its group, key and
//! description. Slash completion, the palette, the help sheet and the slash
//! table in `docs/cheatsheet.md` are all derived from [`COMMANDS`].

/// Where a command is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The client handles it locally.
    Client,
    /// The kernel runs it as a prompt template.
    Kernel,
}

/// The help sheet and cheatsheet section a command belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    App,
    Session,
    Conversation,
    Model,
    Tools,
}

impl Group {
    pub const ALL: [Group; 5] = [
        Group::App,
        Group::Session,
        Group::Conversation,
        Group::Model,
        Group::Tools,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Session => "session",
            Self::Conversation => "conversation",
            Self::Model => "model",
            Self::Tools => "tools and integrations",
        }
    }
}

/// One slash command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub group: Group,
    /// The `[tui.keybinds]` id whose chord also runs this command.
    pub keybind: Option<&'static str>,
    /// The client's default chord for `keybind`.
    pub chord: Option<&'static str>,
    /// The argument hint, empty when the command takes none.
    pub args: &'static str,
    pub description: &'static str,
    pub scope: Scope,
    /// Out of discovery: completion, the palette, help and the cheatsheet. It
    /// still reserves its name and runs when typed.
    pub hidden: bool,
}

const fn client(
    name: &'static str,
    group: Group,
    args: &'static str,
    description: &'static str,
) -> CommandSpec {
    CommandSpec {
        name,
        group,
        keybind: None,
        chord: None,
        args,
        description,
        scope: Scope::Client,
        hidden: false,
    }
}

const fn bound(spec: CommandSpec, keybind: &'static str, chord: &'static str) -> CommandSpec {
    CommandSpec {
        keybind: Some(keybind),
        chord: Some(chord),
        ..spec
    }
}

const fn kernel(spec: CommandSpec) -> CommandSpec {
    CommandSpec {
        scope: Scope::Kernel,
        ..spec
    }
}

/// Every slash command, in help order.
pub const COMMANDS: &[CommandSpec] = &[
    bound(
        client("help", Group::App, "", "commands and keys"),
        "help.show",
        "ctrl+g",
    ),
    client("exit", Group::App, "", "quit plasma"),
    client(
        "settings",
        Group::App,
        "",
        "preferences, permissions, theme and skills",
    ),
    client("new", Group::Session, "", "start a new session"),
    client("home", Group::Session, "", "recent and active sessions"),
    bound(
        client("sessions", Group::Session, "", "browse and switch sessions"),
        "session.list",
        "ctrl+s",
    ),
    client(
        "cd",
        Group::Session,
        "<directory>",
        "change working directory",
    ),
    bound(
        client(
            "tasks",
            Group::Session,
            "",
            "inspect running tasks and subagents",
        ),
        "agents.focus",
        "ctrl+a",
    ),
    client("questions", Group::Session, "", "pending agent questions"),
    client(
        "goal",
        Group::Conversation,
        "[text|status|clear|pause|resume]",
        "manage the session goal",
    ),
    client("diff", Group::Conversation, "", "show changed files"),
    client(
        "compact",
        Group::Conversation,
        "",
        "compact conversation history",
    ),
    kernel(client(
        "review",
        Group::Conversation,
        "[commit|branch|pr]",
        "review code changes",
    )),
    kernel(client(
        "init",
        Group::Conversation,
        "",
        "guided AGENTS.md setup",
    )),
    bound(
        client("models", Group::Model, "[provider/model]", "switch model"),
        "model.list",
        "ctrl+t",
    ),
    client("effort", Group::Model, "[level]", "set reasoning effort"),
    client("skills", Group::Tools, "", "browse skills"),
    client(
        "mcp",
        Group::Tools,
        "[add|import|remove|login|logout <name>]",
        "manage MCP servers",
    ),
    client(
        "connect",
        Group::Tools,
        "[provider [key|code]]",
        "connect a model provider",
    ),
];

/// Find a command by name.
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.name == name)
}

/// Commands listed in completion, the palette, help and the cheatsheet.
pub fn discoverable() -> impl Iterator<Item = &'static CommandSpec> {
    COMMANDS.iter().filter(|spec| !spec.hidden)
}

/// Commands completion offers: the discoverable ones, plus a hidden
/// compatibility command once its exact name is typed, so typing `/theme`
/// reads as known without ever suggesting it.
pub fn completed(typed: &str) -> impl Iterator<Item = &'static CommandSpec> {
    COMMANDS
        .iter()
        .filter(move |spec| !spec.hidden || spec.name == typed)
}

/// Every command name.
pub fn names() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|spec| spec.name)
}

/// The slash-command section of `docs/cheatsheet.md`, generated from the
/// manifest so the page cannot drift from the client.
pub fn cheatsheet() -> String {
    let mut out = String::new();
    for group in Group::ALL {
        out.push_str(&format!("### {}\n\n", capitalise(group.label())));
        out.push_str("| Command | Key | Source | What it does |\n");
        out.push_str("|---|---|---|---|\n");
        for spec in discoverable().filter(|spec| spec.group == group) {
            let usage = if spec.args.is_empty() {
                format!("`/{}`", spec.name)
            } else {
                format!("`/{} {}`", spec.name, spec.args.replace('|', "\\|"))
            };
            let chord = spec
                .chord
                .map(|chord| format!("`{chord}`"))
                .unwrap_or_default();
            let source = match spec.scope {
                Scope::Client => "client",
                Scope::Kernel => "kernel",
            };
            out.push_str(&format!(
                "| {usage} | {chord} | {source} | {}. |\n",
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
