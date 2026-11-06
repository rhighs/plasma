import { Argument, Flag, GlobalFlag } from "effect/unstable/cli"
import { Schema } from "effect"
import { ConfigACLP } from "@plasma/schema/config/aclp"
import { Spec } from "../framework/spec"

export const PrintLogs = GlobalFlag.setting("print-logs")({
  flag: Flag.boolean("print-logs").pipe(
    Flag.withDescription("Print logs to stderr (server logs require --standalone)"),
    Flag.withDefault(false),
  ),
})

declare const PLASMA_CLI_NAME: string | undefined

const ServerParams = {
  standalone: Flag.boolean("standalone").pipe(
    Flag.withDescription("Run with a private server instead of the background service"),
    Flag.withDefault(false),
  ),
  server: Flag.string("server").pipe(
    Flag.withDescription("Connect to a server URL instead of the background service"),
    Flag.optional,
  ),
}

const PermissionParams = {
  auto: Flag.boolean("auto").pipe(
    Flag.withDescription("Auto-approve permissions that are not explicitly denied"),
    Flag.withDefault(false),
  ),
  yolo: Flag.boolean("yolo").pipe(Flag.withDefault(false), Flag.withHidden),
  dangerouslySkipPermissions: Flag.boolean("dangerously-skip-permissions").pipe(
    Flag.withDefault(false),
    Flag.withHidden,
  ),
}

// The interactive TUI accepts these only to refuse them with a pointer to `plasma run`, so they stay out of its help.
const RefusedPermissionParams = {
  auto: Flag.boolean("auto").pipe(Flag.withDefault(false), Flag.withHidden),
  yolo: PermissionParams.yolo,
  dangerouslySkipPermissions: PermissionParams.dangerouslySkipPermissions,
}

const Root = Spec.make(typeof PLASMA_CLI_NAME === "string" ? PLASMA_CLI_NAME : "plasma", {
  description: "Plasma command line interface",
  params: {
    ...ServerParams,
    ...RefusedPermissionParams,
    directory: Argument.string("directory").pipe(
      Argument.withDescription("Directory to start Plasma in"),
      Argument.optional,
    ),
    continue: Flag.boolean("continue").pipe(
      Flag.withAlias("c"),
      Flag.withDescription("Continue the last session"),
      Flag.withDefault(false),
    ),
    session: Flag.string("session").pipe(
      Flag.withAlias("s"),
      Flag.withDescription("Session ID to continue"),
      Flag.optional,
    ),
    prompt: Flag.string("prompt").pipe(Flag.withDescription("Prompt to use"), Flag.optional),
    inline: Flag.boolean("inline").pipe(
      Flag.withDescription("Draw the TUI inline under the terminal scrollback instead of fullscreen"),
      Flag.withDefault(false),
    ),
    fullscreen: Flag.boolean("fullscreen").pipe(
      Flag.withDescription("Draw the TUI on the alternate screen, overriding terminal.screen"),
      Flag.withDefault(false),
    ),
  },
  commands: [
    Spec.make("api", {
      description: "Make a request to the running server",
      params: {
        ...ServerParams,
        request: Argument.string("operation | method path").pipe(
          Argument.withDescription("OpenAPI operation ID, or an HTTP method followed by a path"),
          Argument.variadic({ min: 1, max: 2 }),
        ),
        data: Flag.string("data").pipe(Flag.withAlias("d"), Flag.withDescription("Request body"), Flag.optional),
        header: Flag.string("header").pipe(
          Flag.withAlias("H"),
          Flag.withDescription("Request header in name:value form"),
          Flag.atMost(100),
        ),
        param: Flag.keyValuePair("param").pipe(Flag.withDescription("OpenAPI path or query parameter"), Flag.optional),
      },
    }),
    Spec.make("debug", {
      description: "Debugging and troubleshooting tools",
      commands: [
        Spec.make("agents", { description: "List all agents" }),
        Spec.make("config", { description: "List configuration sources" }),
        Spec.make("paths", {
          description: "Show global paths (data, config, cache, state)",
          params: {
            name: Argument.choice("name", [
              "db",
              "home",
              "data",
              "config",
              "cache",
              "state",
              "tmp",
              "bin",
              "log",
              "repos",
            ]).pipe(
              Argument.withDescription(
                "Print only one path: db, home, data, config, cache, state, tmp, bin, log, repos",
              ),
              Argument.optional,
            ),
          },
        }),
      ],
    }),
    Spec.make("db", {
      description: "Maintain the local database",
      commands: [
        Spec.make("vacuum", {
          description: "Reclaim free space in the database file (stop the service and close every TUI first)",
        }),
      ],
    }),
    Spec.make("auth", {
      description: "manage integrations and credentials",
      commands: [
        Spec.make("list", {
          description: "list integrations and credentials",
          params: {
            ...ServerParams,
            format: Flag.choice("format", ["default", "json"]).pipe(
              Flag.withDescription("Output format"),
              Flag.withDefault("default"),
            ),
          },
        }),
        Spec.make("login", {
          description: "connect an integration",
          params: {
            ...ServerParams,
            target: Argument.string("target").pipe(
              Argument.withDescription("Integration ID, name, or well-known provider URL"),
              Argument.optional,
            ),
            method: Flag.string("method").pipe(Flag.withDescription("Authentication method ID"), Flag.optional),
            answer: Flag.string("answer").pipe(
              Flag.withDescription("Provider form answer (key=value; repeat for multiple fields)"),
              Flag.atMost(100),
            ),
          },
        }),
        Spec.make("logout", {
          description: "log out of a saved account",
          params: {
            ...ServerParams,
            target: Argument.string("target").pipe(
              Argument.withDescription("Integration ID or name"),
              Argument.optional,
            ),
            credential: Argument.string("credential").pipe(
              Argument.withDescription("Credential ID or label (opens an account picker when omitted)"),
              Argument.optional,
            ),
          },
        }),
        Spec.make("switch", {
          description: "switch the active account for an integration",
          params: {
            ...ServerParams,
            target: Argument.string("target").pipe(
              Argument.withDescription("Integration ID or name"),
              Argument.optional,
            ),
            credential: Argument.string("credential").pipe(
              Argument.withDescription("Credential ID or label (opens an account picker when omitted)"),
              Argument.optional,
            ),
          },
        }),
      ],
    }),
    Spec.make("mcp", {
      description: "Manage MCP (Model Context Protocol) servers",
      commands: [
        Spec.make("list", { description: "List configured MCP servers and their status" }),
        Spec.make("add", {
          description: "Add an MCP server to your configuration",
          params: {
            name: Argument.string("name").pipe(Argument.withDescription("Name of the MCP server")),
            command: Argument.string("command").pipe(
              Argument.withDescription("Command and arguments for a local server, passed after --"),
              Argument.variadic({ min: 0 }),
            ),
            url: Flag.string("url").pipe(Flag.withDescription("URL for a remote MCP server"), Flag.optional),
            header: Flag.keyValuePair("header").pipe(
              Flag.withDescription("HTTP header for a remote server, as name=value"),
              Flag.optional,
            ),
            env: Flag.keyValuePair("env").pipe(
              Flag.withDescription("Environment variable for a local server, as name=value"),
              Flag.optional,
            ),
            global: Flag.boolean("global").pipe(
              Flag.withDescription("Write to the global config instead of the project config"),
              Flag.withDefault(false),
            ),
          },
        }),
        Spec.make("auth", {
          description: "Authenticate with an OAuth-capable remote MCP server",
          params: {
            name: Argument.string("name").pipe(Argument.withDescription("Name of the MCP server"), Argument.optional),
          },
        }),
        Spec.make("logout", {
          description: "Remove stored OAuth credentials for an MCP server",
          params: { name: Argument.string("name").pipe(Argument.withDescription("Name of the MCP server")) },
        }),
      ],
    }),
    Spec.make("aclp", {
      description: "Manage Agent Context Lifecycle Protocol providers",
      commands: [
        Spec.make("list", { description: "List configured context providers" }),
        Spec.make("add", {
          description: "Add a context provider to your configuration",
          params: {
            name: Argument.string("name").pipe(
              Argument.withDescription("Name of the provider; it must match the id the provider reports"),
            ),
            command: Argument.string("command").pipe(
              Argument.withDescription("Command and arguments that start the provider, passed after --"),
              Argument.variadic({ min: 0 }),
            ),
            env: Flag.keyValuePair("env").pipe(
              Flag.withDescription("Environment variable for the provider, as name=value"),
              Flag.optional,
            ),
            required: Flag.boolean("required").pipe(
              Flag.withDescription("Fail a model step when this provider cannot resolve"),
              Flag.withDefault(false),
            ),
            event: Flag.choice("event", ConfigACLP.Event.literals).pipe(
              Flag.withDescription("Session event sent to the provider (repeat for multiple events)"),
              Flag.atLeast(0),
            ),
            inputField: Flag.choice("input-field", ConfigACLP.InputField.literals).pipe(
              Flag.withDescription("Session input the provider may read (repeat for multiple fields)"),
              Flag.atLeast(0),
            ),
            global: Flag.boolean("global").pipe(
              Flag.withDescription("Write to the global config instead of the project config"),
              Flag.withDefault(false),
            ),
          },
        }),
        Spec.make("remove", {
          description: "Remove a context provider from your configuration",
          params: {
            name: Argument.string("name").pipe(Argument.withDescription("Name of the provider")),
            global: Flag.boolean("global").pipe(
              Flag.withDescription("Remove from the global config instead of the project config"),
              Flag.withDefault(false),
            ),
          },
        }),
      ],
    }),
    Spec.make("plugin", {
      description: "Manage plugins",
      commands: [
        Spec.make("list", {
          description: "List plugins",
          params: {
            builtin: Flag.boolean("builtin").pipe(
              Flag.withDescription("Include built-in server plugins"),
              Flag.withDefault(false),
            ),
          },
        }),
        Spec.make("add", {
          description: "Install a plugin and add it to the global configuration",
          params: {
            package: Argument.string("package").pipe(Argument.withDescription("npm registry or Git package specifier")),
          },
        }),
        Spec.make("check", {
          description: "Check package plugins for updates",
          params: {
            target: Argument.string("target").pipe(
              Argument.withDescription("Configured package target"),
              Argument.optional,
            ),
          },
        }),
        Spec.make("update", {
          description: "Update package plugins",
          params: {
            target: Argument.string("target").pipe(
              Argument.withDescription("Configured package target; omit to update all outdated plugins"),
              Argument.optional,
            ),
          },
        }),
        Spec.make("remove", {
          description: "Remove a plugin from global configuration",
          params: {
            package: Argument.string("package").pipe(Argument.withDescription("configured package specifier")),
          },
        }),
      ],
    }),
    Spec.make("extension", {
      description: "Manage local extensions",
      commands: [
        Spec.make("list", {
          description: "List installed extensions, or those offered by a local index file",
          params: {
            index: Flag.string("index").pipe(Flag.withDescription("Local index file to list"), Flag.optional),
          },
        }),
        Spec.make("install", {
          description: "Install an extension from a local directory or index entry; it starts disabled and ungranted",
          params: {
            source: Argument.string("source").pipe(Argument.withDescription("Directory, or extension id with --index")),
            index: Flag.string("index").pipe(Flag.withDescription("Local index file"), Flag.optional),
          },
        }),
        Spec.make("update", {
          description: "Update an installed extension to a newer local version",
          params: {
            source: Argument.string("source").pipe(Argument.withDescription("Directory, or extension id with --index")),
            index: Flag.string("index").pipe(Flag.withDescription("Local index file"), Flag.optional),
          },
        }),
        Spec.make("enable", {
          description: "Enable an installed extension",
          params: { id: Argument.string("id").pipe(Argument.withDescription("Extension id")) },
        }),
        Spec.make("disable", {
          description: "Disable an installed extension",
          params: { id: Argument.string("id").pipe(Argument.withDescription("Extension id")) },
        }),
        Spec.make("grant", {
          description: "Grant declared permissions to an extension",
          params: {
            id: Argument.string("id").pipe(Argument.withDescription("Extension id")),
            permissions: Argument.string("permission").pipe(
              Argument.withDescription("fs.read, fs.write, network, shell or session"),
              Argument.variadic({ min: 1 }),
            ),
          },
        }),
        Spec.make("revoke", {
          description: "Revoke granted permissions from an extension",
          params: {
            id: Argument.string("id").pipe(Argument.withDescription("Extension id")),
            permissions: Argument.string("permission").pipe(
              Argument.withDescription("fs.read, fs.write, network, shell or session"),
              Argument.variadic({ min: 1 }),
            ),
          },
        }),
        Spec.make("uninstall", {
          description: "Uninstall an extension and delete its files",
          params: { id: Argument.string("id").pipe(Argument.withDescription("Extension id")) },
        }),
      ],
    }),
    Spec.make("skills", {
      description: "Manage agent skills (SKILL.md), compatible with npx skills",
      commands: [
        Spec.make("install", {
          description: "Install skills from a git repository, owner/repo shorthand or local path",
          aliases: ["add"],
          params: {
            source: Argument.string("source").pipe(
              Argument.withDescription("owner/repo[#ref], git URL[#ref] or local path"),
            ),
            global: Flag.boolean("global").pipe(
              Flag.withAlias("g"),
              Flag.withDescription("Install to ~/.agents/skills instead of ./.agents/skills"),
              Flag.withDefault(false),
            ),
            skill: Flag.string("skill").pipe(
              Flag.withAlias("s"),
              Flag.withDescription("Skill to install; repeat for several, '*' for all"),
              Flag.atMost(100),
            ),
            yes: Flag.boolean("yes").pipe(
              Flag.withAlias("y"),
              Flag.withDescription("Skip prompts: install every skill found and replace existing ones"),
              Flag.withDefault(false),
            ),
            force: Flag.boolean("force").pipe(
              Flag.withDescription("Replace existing skills with different content"),
              Flag.withDefault(false),
            ),
          },
        }),
        Spec.make("list", {
          description: "List installed skills in ./.agents/skills and ~/.agents/skills",
          aliases: ["ls"],
          params: {
            global: Flag.boolean("global").pipe(
              Flag.withAlias("g"),
              Flag.withDescription("Only list global skills"),
              Flag.withDefault(false),
            ),
          },
        }),
        Spec.make("remove", {
          description: "Remove an installed skill",
          aliases: ["rm"],
          params: {
            name: Argument.string("name").pipe(Argument.withDescription("Installed skill directory name")),
            global: Flag.boolean("global").pipe(
              Flag.withAlias("g"),
              Flag.withDescription("Remove from ~/.agents/skills instead of ./.agents/skills"),
              Flag.withDefault(false),
            ),
          },
        }),
      ],
    }),
    Spec.make("models", {
      description: "List all available models",
      params: ServerParams,
    }),
    Spec.make("run", {
      description: "Run Plasma with a message",
      params: {
        ...ServerParams,
        message: Argument.string("message").pipe(
          Argument.withDescription("Message to send"),
          Argument.variadic({ min: 0 }),
        ),
        continue: Flag.boolean("continue").pipe(
          Flag.withAlias("c"),
          Flag.withDescription("Continue the last session"),
          Flag.withDefault(false),
        ),
        session: Flag.string("session").pipe(
          Flag.withAlias("s"),
          Flag.withDescription("Session ID to continue"),
          Flag.optional,
        ),
        fork: Flag.boolean("fork").pipe(
          Flag.withDescription("Fork the session before continuing"),
          Flag.withDefault(false),
        ),
        model: Flag.string("model").pipe(
          Flag.withAlias("m"),
          Flag.withDescription("Model to use in the format provider/model#variant"),
          Flag.optional,
        ),
        agent: Flag.string("agent").pipe(Flag.withDescription("Agent to use"), Flag.optional),
        format: Flag.choice("format", ["default", "json"]).pipe(
          Flag.withDescription("Output format"),
          Flag.withDefault("default"),
        ),
        file: Flag.string("file").pipe(
          Flag.withAlias("f"),
          Flag.withDescription("File to attach to the message"),
          Flag.atMost(100),
        ),
        title: Flag.string("title").pipe(Flag.withDescription("Session title"), Flag.optional),
        thinking: Flag.boolean("thinking").pipe(Flag.withDescription("Show thinking blocks"), Flag.withDefault(false)),
        ...PermissionParams,
      },
    }),
    Spec.make("session", {
      description: "Manage sessions",
      commands: [
        Spec.make("list", {
          description: "List top-level sessions in the current project, newest first",
          params: {
            ...ServerParams,
            maxCount: Flag.integer("max-count").pipe(
              Flag.withAlias("n"),
              Flag.withSchema(Schema.Int.check(Schema.isGreaterThanOrEqualTo(1))),
              Flag.withDescription("Limit to N most recent sessions (default: 100)"),
              Flag.optional,
            ),
            format: Flag.choice("format", ["table", "json"]).pipe(
              Flag.withDescription("Output format"),
              Flag.withDefault("table"),
            ),
          },
        }),
        Spec.make("delete", {
          description: "Delete a session and its child sessions",
          params: {
            ...ServerParams,
            sessionID: Argument.string("sessionID").pipe(Argument.withDescription("Session ID to delete")),
          },
        }),
        Spec.make("prune", {
          description:
            "Delete top-level sessions, with their child sessions, not updated in the last N days, across all projects",
          params: {
            ...ServerParams,
            olderThan: Flag.integer("older-than").pipe(
              Flag.withSchema(Schema.Int.check(Schema.isGreaterThanOrEqualTo(1))),
              Flag.withDescription("Only sessions not updated in the last N days"),
            ),
            archived: Flag.boolean("archived").pipe(
              Flag.withDescription("Only archived sessions"),
              Flag.withDefault(false),
            ),
            dryRun: Flag.boolean("dry-run").pipe(
              Flag.withDescription("List the sessions that would be deleted without deleting them"),
              Flag.withDefault(false),
            ),
          },
        }),
        Spec.make("rename", {
          description: "Rename a session",
          params: {
            ...ServerParams,
            sessionID: Argument.string("sessionID").pipe(Argument.withDescription("Session ID to rename")),
            title: Argument.string("title").pipe(Argument.withDescription("New session title")),
          },
        }),
        Spec.make("export", {
          description: "Export session data as JSON",
          params: {
            ...ServerParams,
            session: Argument.string("session").pipe(
              Argument.withDescription("Session ID to export"),
              Argument.optional,
            ),
            sanitize: Flag.boolean("sanitize").pipe(
              Flag.withDescription("Redact sensitive transcript and file data"),
              Flag.withDefault(false),
            ),
          },
        }),
        Spec.make("import", {
          description: "Import session data from a JSON file or URL",
          params: {
            ...ServerParams,
            file: Argument.string("file").pipe(Argument.withDescription("JSON file or URL to import")),
            directory: Flag.string("directory").pipe(
              Flag.withDescription("Directory in which to import the session"),
              Flag.optional,
            ),
          },
        }),
      ],
    }),
    Spec.make("service", {
      description: "Manage the background server",
      commands: [
        Spec.make("start", { description: "Start the background server" }),
        Spec.make("restart", { description: "Restart the background server" }),
        Spec.make("status", { description: "Show background server status" }),
        Spec.make("stop", { description: "Stop the background server" }),
        Spec.make("install", { description: "Start the background server at login and keep it running (macOS)" }),
        Spec.make("uninstall", { description: "Remove the login service for the background server (macOS)" }),
        Spec.make("get", {
          description: "Get service configuration",
          params: {
            key: Argument.string("key").pipe(Argument.withDescription("Service setting or env"), Argument.optional),
            name: Argument.string("name").pipe(
              Argument.withDescription("Environment variable name"),
              Argument.optional,
            ),
          },
        }),
        Spec.make("set", {
          description: "Set service configuration",
          params: {
            key: Argument.string("key").pipe(Argument.withDescription("Service setting or env")),
            value: Argument.string("value").pipe(
              Argument.withDescription("Setting value or environment variable name"),
            ),
            nestedValue: Argument.string("env-value").pipe(
              Argument.withDescription("Environment variable value"),
              Argument.optional,
            ),
          },
        }),
        Spec.make("unset", {
          description: "Unset service configuration",
          params: {
            key: Argument.string("key").pipe(Argument.withDescription("Service setting or env")),
            name: Argument.string("name").pipe(
              Argument.withDescription("Environment variable name"),
              Argument.optional,
            ),
          },
        }),
      ],
    }),

    Spec.make("remote", {
      description: "Connect this machine to a remote control plane",
      commands: [
        Spec.make("pair", {
          description: "Pair this machine with an account",
          params: {
            server: Flag.string("server").pipe(
              Flag.withDescription("Control-plane URL, for example https://remote.example.com"),
            ),
            name: Flag.string("name").pipe(Flag.withDescription("Display name for this machine"), Flag.optional),
          },
        }),
        Spec.make("status", { description: "Show this machine's pairing state" }),
        Spec.make("connect", {
          description: "Keep this machine reachable from the control plane",
          params: ServerParams,
        }),
        Spec.make("unpair", { description: "Forget this machine's pairing" }),
      ],
    }),
    Spec.make("reload", {
      description: "Reload configuration",
      params: {
        ...ServerParams,
      },
    }),
    Spec.make("serve", {
      description: "Start the v2 API server",
      params: {
        hostname: Flag.string("hostname").pipe(Flag.optional),
        port: Flag.integer("port").pipe(Flag.optional),
        cors: Flag.string("cors").pipe(
          Flag.withSchema(Schema.NonEmptyString),
          Flag.withDescription("Additional allowed CORS origin (repeat for multiple origins)"),
          Flag.atLeast(0),
        ),
        service: Flag.boolean("service").pipe(Flag.withDefault(false)),
        stdio: Flag.boolean("stdio").pipe(Flag.withDefault(false)),
      },
    }),
  ],
})

export const Commands = Root
