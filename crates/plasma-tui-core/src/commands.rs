#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Client,
    Kernel,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub group: Group,
    pub keybind: Option<&'static str>,
    pub chord: Option<&'static str>,
    pub args: &'static str,
    pub description: &'static str,
    pub scope: Scope,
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
        "preferences, theme, skills, compaction and resources",
    ),
    client("new", Group::Session, "", "start a new session"),
    client("home", Group::Session, "", "recent and active sessions"),
    bound(
        client("resume", Group::Session, "", "browse and switch sessions"),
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

pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.name == name)
}

pub fn discoverable() -> impl Iterator<Item = &'static CommandSpec> {
    COMMANDS.iter()
}

pub fn names() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|spec| spec.name)
}

pub fn cheatsheet() -> String {
    let mut out = String::new();
    for group in Group::ALL {
        out.push_str(&format!("### {}\n\n", capitalise(group.label())));
        out.push_str("| Command | Key | Source | What it does |\n");
        out.push_str("| --- | --- | --- | --- |\n");
        for spec in discoverable().filter(|spec| spec.group == group) {
            let usage = if spec.args.is_empty() {
                format!("`/{}`", spec.name)
            } else {
                format!("`/{} {}`", spec.name, spec.args.replace('|', "\\|"))
            };
            let chord = spec
                .chord
                .map_or_else(|| "-".to_string(), |chord| format!("`{chord}`"));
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
