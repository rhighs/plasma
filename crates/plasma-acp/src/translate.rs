use std::collections::HashMap;
use std::path::{Path, PathBuf};

use agent_client_protocol_schema::MaybeUndefined;
use agent_client_protocol_schema::v2::{
    AgentMessage, AgentThought, CompactionStatus, CompactionUpdate, ContentBlock, Diff, DiffChange,
    DiffFileType, EmbeddedResource, EmbeddedResourceResource, Error, PlanEntry, PlanEntryPriority,
    PlanEntryStatus, PlanUpdate, PlanUpdateContent, SessionReference, SessionUpdate, Terminal,
    TerminalExitStatus, TerminalOutput, TerminalUpdate, TextResourceContents, ToolCallContent,
    ToolCallLocation, ToolCallStatus, ToolCallUpdate, ToolKind, UserMessage,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use plasma_kernel::todo::{TodoItem, TodoStatus};
use plasma_kernel::{Attachment, Image, Task};
use plasma_store::Message;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use url::Url;

const RESOURCE_LINK_MAX_BYTES: usize = 512 * 1024;

pub(crate) fn format_rfc3339_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1_000);
    let millis = ms.rem_euclid(1_000);
    let days = secs.div_euclid(86_400);
    let sec_of_day = secs.rem_euclid(86_400);
    let hour = sec_of_day / 3_600;
    let minute = (sec_of_day % 3_600) / 60;
    let second = sec_of_day % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

pub(crate) async fn prompt_to_plasma(
    blocks: &[ContentBlock],
) -> Result<(String, Vec<Attachment>, Vec<Image>), Error> {
    if blocks.is_empty() {
        return Err(Error::invalid_params().data("prompt must contain at least one content block"));
    }

    let mut text = String::new();
    let mut files: Vec<Attachment> = Vec::new();
    let mut images: Vec<Image> = Vec::new();

    for block in blocks {
        match block {
            ContentBlock::Text(t) => {
                if !text.is_empty() && !t.text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&t.text);
            }
            ContentBlock::Resource(embedded) => match &embedded.resource {
                EmbeddedResourceResource::TextResourceContents(res) => {
                    let path = uri_to_path_string(&res.uri);
                    files.push(Attachment {
                        path,
                        text: res.text.clone(),
                    });
                }
                EmbeddedResourceResource::BlobResourceContents(_) => {
                    return Err(
                        Error::invalid_params().data("binary embedded resources are not supported")
                    );
                }
                _ => {
                    return Err(
                        Error::invalid_params().data("unsupported embedded resource variant")
                    );
                }
            },
            ContentBlock::ResourceLink(link) => {
                if let Some(local_path) = file_uri_path(&link.uri)
                    && let Some(content) = read_bounded_utf8(&local_path).await
                {
                    files.push(Attachment {
                        path: local_path.to_string_lossy().into_owned(),
                        text: content,
                    });
                } else {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&format!("[resource: {} ({})]", link.name, link.uri));
                }
            }
            ContentBlock::Image(img) => {
                let media_type: &str = img.mime_type.as_ref();
                if img.data.is_empty() || !media_type.starts_with("image/") {
                    return Err(Error::invalid_params()
                        .data("image content blocks need base64 data and an image/* mime type"));
                }
                images.push(Image {
                    media_type: media_type.to_owned(),
                    data: img.data.clone(),
                });
            }
            ContentBlock::Audio(_) => {
                return Err(Error::invalid_params()
                    .data("audio content blocks are not supported by this agent"));
            }
            _ => {
                return Err(Error::invalid_params().data("unsupported content block type"));
            }
        }
    }

    if text.trim().is_empty() {
        if !files.is_empty() {
            text.push_str("Please inspect the attached files.");
        } else if !images.is_empty() {
            text.push_str("Please inspect the attached images.");
        } else {
            return Err(Error::invalid_params().data("prompt text must not be empty"));
        }
    }

    Ok((text, files, images))
}

async fn read_bounded_utf8(path: &Path) -> Option<String> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    if !meta.is_file() || meta.len() > RESOURCE_LINK_MAX_BYTES as u64 {
        return None;
    }
    let file = tokio::fs::File::open(path).await.ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take((RESOURCE_LINK_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    if bytes.len() > RESOURCE_LINK_MAX_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let parsed = Url::parse(uri).ok()?;
    if parsed.scheme() != "file" {
        return None;
    }
    parsed.to_file_path().ok()
}

fn uri_to_path_string(uri: &str) -> String {
    file_uri_path(uri)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| uri.to_owned())
}

pub(crate) fn tool_kind(name: &str) -> ToolKind {
    match name {
        "read" | "ls" | "list" => ToolKind::Read,
        "edit" | "write" | "patch" => ToolKind::Edit,
        "grep" | "glob" | "find" | "web_search" => ToolKind::Search,
        "web_fetch" => ToolKind::Fetch,
        "shell" | "bash" => ToolKind::Execute,
        "todo" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

fn is_shell_tool(name: &str) -> bool {
    matches!(name, "shell" | "bash")
}

pub(crate) fn is_shell_command_tool(name: &str, input: &Value) -> bool {
    is_shell_tool(name)
        && input
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|c| !c.trim().is_empty())
}

pub(crate) fn is_foreground_shell(name: &str, input: &Value) -> bool {
    is_shell_command_tool(name, input)
        && input.get("run_in_background").and_then(Value::as_bool) != Some(true)
}

pub(crate) fn is_cancelled_tool_error(data: &Value) -> bool {
    data.pointer("/metadata/cancelled").and_then(Value::as_bool) == Some(true)
        || data.pointer("/metadata/aborted").and_then(Value::as_bool) == Some(true)
}

pub(crate) fn terminal_id_for_call(call_id: &str) -> String {
    format!("term_{call_id}")
}

pub(crate) fn tool_title(name: &str, input: &Value) -> String {
    match name {
        "read" => input
            .get("path")
            .and_then(Value::as_str)
            .map_or_else(|| "Read file".to_owned(), |p| format!("Read {p}")),
        "edit" => input
            .get("path")
            .and_then(Value::as_str)
            .map_or_else(|| "Edit file".to_owned(), |p| format!("Edit {p}")),
        "write" => input
            .get("path")
            .and_then(Value::as_str)
            .map_or_else(|| "Write file".to_owned(), |p| format!("Write {p}")),
        "shell" | "bash" => input
            .get("command")
            .and_then(Value::as_str)
            .map(|c| {
                let first = c.lines().next().unwrap_or(c).trim();
                let short = truncate_chars(first, 80);
                format!("Run {short}")
            })
            .unwrap_or_else(|| "Run shell command".to_owned()),
        "grep" => input.get("pattern").and_then(Value::as_str).map_or_else(
            || "Search files".to_owned(),
            |p| format!("Search {}", truncate_chars(p, 60)),
        ),
        "glob" | "find" => input.get("pattern").and_then(Value::as_str).map_or_else(
            || "Find files".to_owned(),
            |p| format!("Find {}", truncate_chars(p, 60)),
        ),
        "web_search" => input.get("query").and_then(Value::as_str).map_or_else(
            || "Web search".to_owned(),
            |q| format!("Search web: {}", truncate_chars(q, 60)),
        ),
        "web_fetch" => input.get("url").and_then(Value::as_str).map_or_else(
            || "Fetch URL".to_owned(),
            |u| format!("Fetch {}", truncate_chars(u, 60)),
        ),
        "todo" => "Update plan".to_owned(),
        "agent" => input
            .get("description")
            .and_then(Value::as_str)
            .map_or_else(|| "Run subagent".to_owned(), |d| truncate_chars(d, 80)),
        "skill" => input
            .get("name")
            .and_then(Value::as_str)
            .map_or_else(|| "Load skill".to_owned(), |n| format!("Load skill {n}")),
        _ => name.to_owned(),
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

fn resolve_abs_path(raw: &str, cwd: &Path) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

pub(crate) fn tool_locations(input: &Value, data: &Value, cwd: &Path) -> Vec<ToolCallLocation> {
    let path_str = data
        .pointer("/file/path")
        .and_then(Value::as_str)
        .or_else(|| input.get("path").and_then(Value::as_str));
    let Some(path_str) = path_str.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let abs = resolve_abs_path(path_str, cwd);
    let mut loc = ToolCallLocation::new(abs);
    if let Some(line) = input
        .get("offset")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
    {
        loc = loc.line(line);
    }
    vec![loc]
}

fn build_acp_diff(tool_name: &str, abs_path: &Path, raw_patch: &str) -> Option<Diff> {
    if raw_patch.trim().is_empty() {
        return None;
    }
    let path_str = abs_path.to_string_lossy();
    let quoted = git_quote_path(&path_str);

    let is_add = tool_name == "write"
        && raw_patch
            .lines()
            .any(|l| l.starts_with("@@ -0,0 ") || l.starts_with("@@ -1,0 "));
    let change = if is_add {
        DiffChange::add(abs_path.to_path_buf()).file_type(DiffFileType::Text)
    } else {
        DiffChange::modify(abs_path.to_path_buf()).file_type(DiffFileType::Text)
    };

    let mut git_patch = String::with_capacity(raw_patch.len() + quoted.len() * 4 + 64);
    git_patch.push_str("diff --git ");
    git_patch.push_str(&quoted);
    git_patch.push(' ');
    git_patch.push_str(&quoted);
    git_patch.push('\n');

    let mut lines = raw_patch.lines();
    let first = lines.next();
    let second = lines.next();
    match (first, second) {
        (Some(l1), Some(l2)) if l1.starts_with("--- ") && l2.starts_with("+++ ") => {
            if is_add {
                git_patch.push_str("--- /dev/null\n");
            } else {
                git_patch.push_str("--- ");
                git_patch.push_str(&quoted);
                git_patch.push('\n');
            }
            git_patch.push_str("+++ ");
            git_patch.push_str(&quoted);
            git_patch.push('\n');
            for rest in lines {
                git_patch.push_str(rest);
                git_patch.push('\n');
            }
        }
        _ => {
            git_patch.push_str(raw_patch);
            if !git_patch.ends_with('\n') {
                git_patch.push('\n');
            }
        }
    }

    Some(Diff::patch(git_patch, vec![change]))
}

fn git_quote_path(path: &str) -> String {
    let needs_quote = path
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\\' || c.is_control());
    if !needs_quote {
        return path.to_owned();
    }
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for ch in path.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).as_bytes() {
                    out.push_str(&format!("\\{b:03o}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn signal_name(sig: i64) -> String {
    match sig {
        1 => "SIGHUP".to_owned(),
        2 => "SIGINT".to_owned(),
        3 => "SIGQUIT".to_owned(),
        9 => "SIGKILL".to_owned(),
        13 => "SIGPIPE".to_owned(),
        14 => "SIGALRM".to_owned(),
        15 => "SIGTERM".to_owned(),
        n => format!("SIG{n}"),
    }
}

fn terminal_exit_status(data: &Value) -> TerminalExitStatus {
    let mut status = TerminalExitStatus::new();
    if let Some(code) = data.get("exit").and_then(Value::as_i64) {
        status = status.exit_code(code);
    }
    if let Some(sig) = data.pointer("/metadata/signal").and_then(Value::as_i64) {
        status = status.signal(signal_name(sig));
    }
    status
}

pub(crate) fn parse_bg_shell_exit(task: &Task) -> TerminalExitStatus {
    if task.status == "completed" {
        return TerminalExitStatus::new().exit_code(0);
    }
    if task.status == "cancelled" {
        return TerminalExitStatus::new().signal("SIGTERM");
    }
    if let Some(err) = task.error.as_deref() {
        if let Some(rest) = err
            .split_once("exit code ")
            .or_else(|| err.split_once("Exit code: "))
            .or_else(|| err.split_once("exit "))
            .map(|(_, r)| r)
            && let Some(tok) = rest.split(|c: char| !c.is_ascii_digit() && c != '-').next()
            && !tok.is_empty()
            && let Ok(code) = tok.parse::<i64>()
        {
            return TerminalExitStatus::new().exit_code(code);
        }
        if let Some((_, rest)) = err.split_once("killed by signal ")
            && let Some(tok) = rest.split_whitespace().next()
        {
            let tok = tok.trim_end_matches(['.', ',', ')']);
            if let Ok(sig) = tok.parse::<i64>() {
                return TerminalExitStatus::new().signal(signal_name(sig));
            }
            if is_signal_token(tok) {
                return TerminalExitStatus::new().signal(tok);
            }
        }
        if let Some((_, rest)) = err.split_once("killed by ")
            && let Some(tok) = rest.split_whitespace().next()
        {
            let tok = tok.trim_end_matches(['.', ',', ')']);
            if is_signal_token(tok) {
                return TerminalExitStatus::new().signal(tok);
            }
            return TerminalExitStatus::new();
        }
    }
    TerminalExitStatus::new().exit_code(1)
}

fn is_signal_token(tok: &str) -> bool {
    tok.len() >= 4
        && tok.starts_with("SIG")
        && tok[3..]
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub(crate) fn todos_to_plan(items: &[TodoItem]) -> PlanUpdate {
    let entries = items
        .iter()
        .map(|item| {
            let status = match item.status {
                TodoStatus::Pending => PlanEntryStatus::Pending,
                TodoStatus::InProgress => PlanEntryStatus::InProgress,
                TodoStatus::Done => PlanEntryStatus::Completed,
                TodoStatus::Skipped | TodoStatus::Failed => PlanEntryStatus::Cancelled,
            };
            let content = match item.owner.as_deref().filter(|o| !o.is_empty()) {
                Some(owner) => format!("[{owner}] {}", item.title),
                None => item.title.clone(),
            };
            PlanEntry::new(content, PlanEntryPriority::Medium, status)
        })
        .collect();
    PlanUpdate::new(PlanUpdateContent::items("default", entries))
}

fn tool_final_content(
    name: &str,
    call_id: &str,
    input: &Value,
    data: &Value,
    cwd: &Path,
    session_ref: Option<&str>,
) -> Vec<ToolCallContent> {
    let mut content = Vec::new();
    if is_shell_command_tool(name, input) {
        let tid = data
            .pointer("/metadata/task_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| terminal_id_for_call(call_id));
        content.push(ToolCallContent::Terminal(Terminal::new(tid)));
        return content;
    }

    if let Some(child_sid) = session_ref.filter(|s| !s.is_empty()) {
        content.push(ToolCallContent::Session(SessionReference::new(child_sid)));
    }

    let mut has_diff = false;
    if let Some(raw_patch) = data.get("patch").and_then(Value::as_str)
        && let Some(path_str) = data
            .pointer("/file/path")
            .and_then(Value::as_str)
            .or_else(|| input.get("path").and_then(Value::as_str))
        && let Some(diff) = build_acp_diff(name, &resolve_abs_path(path_str, cwd), raw_patch)
    {
        content.push(ToolCallContent::Diff(Box::new(diff)));
        has_diff = true;
    }

    if let Some(output) = data.get("output").and_then(Value::as_str)
        && !output.is_empty()
        && !has_diff
    {
        content.push(ToolCallContent::from(ContentBlock::from(output)));
    }

    content
}

#[expect(
    clippy::too_many_arguments,
    reason = "shared translation helper keeps live bridge and replay updates identical"
)]
pub(crate) fn completed_tool_updates(
    name: &str,
    call_id: &str,
    input: &Value,
    data: &Value,
    status: ToolCallStatus,
    cwd: &Path,
    include_raw_input: bool,
    clear_caps: bool,
    session_ref: Option<&str>,
) -> Vec<SessionUpdate> {
    let mut updates = Vec::new();
    let is_bg_shell = data
        .pointer("/metadata/task_id")
        .and_then(Value::as_str)
        .is_some();
    if is_shell_command_tool(name, input) && !is_bg_shell {
        let tid = terminal_id_for_call(call_id);
        let mut term = TerminalUpdate::new(tid.as_str()).exit_status(terminal_exit_status(data));
        if include_raw_input {
            term = term.cwd(cwd.to_path_buf());
            if let Some(cmd) = input.get("command").and_then(Value::as_str) {
                term = term.command(cmd);
            }
        }
        if clear_caps {
            term = term.capabilities(MaybeUndefined::Null);
        }
        if let Some(output) = data.get("output").and_then(Value::as_str) {
            term = term.output(TerminalOutput::new(BASE64.encode(output.as_bytes())));
        }
        updates.push(SessionUpdate::TerminalUpdate(term));
    }

    let locations = tool_locations(input, data, cwd);
    let content = tool_final_content(name, call_id, input, data, cwd, session_ref);
    let mut tc = ToolCallUpdate::new(call_id)
        .name(name)
        .title(tool_title(name, input))
        .kind(tool_kind(name))
        .status(status);
    if include_raw_input {
        tc = tc.raw_input(input.clone());
    }
    if clear_caps {
        tc = tc.capabilities(MaybeUndefined::Null);
    }
    if !locations.is_empty() {
        tc = tc.locations(locations);
    }
    if !content.is_empty() {
        tc = tc.content(content);
    }
    if let Some(output) = data.get("output")
        && !output.is_null()
    {
        tc = tc.raw_output(json!({
            "output": output,
            "exit": data.get("exit"),
            "metadata": data.get("metadata"),
        }));
    }
    updates.push(SessionUpdate::ToolCallUpdate(tc));
    updates
}

fn legacy_user_blocks(msg: &Message, cwd: &Path) -> Vec<ContentBlock> {
    let mut blocks: Vec<ContentBlock> = Vec::new();
    for part in &msg.parts {
        if part.data.get("synthetic") == Some(&json!(true)) {
            continue;
        }
        match part.kind.as_str() {
            "text" => {
                if let Some(text) = part.data.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    blocks.push(ContentBlock::from(text));
                }
            }
            "file" => {
                if let Some(text) = part.data.get("text").and_then(Value::as_str) {
                    let path_str = part
                        .data
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or("attachment");
                    let uri = Url::from_file_path(resolve_abs_path(path_str, cwd))
                        .map(|u| u.to_string())
                        .unwrap_or_else(|()| path_str.to_owned());
                    blocks.push(ContentBlock::Resource(EmbeddedResource::new(
                        EmbeddedResourceResource::TextResourceContents(TextResourceContents::new(
                            text, uri,
                        )),
                    )));
                }
            }
            _ => {}
        }
    }
    blocks
}

fn user_message_id(msg: &Message) -> String {
    msg.data
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|rid| rid.starts_with("acp:") || rid.starts_with("acp_n_"))
        .map(|rid| format!("usr_{rid}"))
        .unwrap_or_else(|| msg.id.clone())
}

pub(crate) fn replay_message(
    msg: &Message,
    cwd: &Path,
    tool_sessions: &HashMap<String, String>,
) -> Vec<SessionUpdate> {
    let mut updates = Vec::new();
    match msg.role.as_str() {
        "user" => {
            if msg.data.get("synthetic") == Some(&json!(true)) {
                return updates;
            }
            let blocks = msg
                .data
                .get("acp_prompt")
                .and_then(|v| Vec::<ContentBlock>::deserialize(v).ok())
                .unwrap_or_else(|| legacy_user_blocks(msg, cwd));
            if !blocks.is_empty() {
                updates.push(SessionUpdate::UserMessage(
                    UserMessage::new(user_message_id(msg)).content(blocks),
                ));
            }
        }
        "assistant" => {
            let mut thought_idx: u64 = 0;
            for part in &msg.parts {
                match part.kind.as_str() {
                    "reasoning" => {
                        let hidden = part
                            .data
                            .get("hidden")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if !hidden
                            && let Some(text) = part.data.get("text").and_then(Value::as_str)
                            && !text.trim().is_empty()
                        {
                            let ordinal = part
                                .data
                                .get("ordinal")
                                .and_then(Value::as_u64)
                                .unwrap_or(thought_idx);
                            thought_idx = thought_idx.max(ordinal + 1);
                            let tid = format!("{}:reasoning:{ordinal}", msg.id);
                            updates.push(SessionUpdate::AgentThought(
                                AgentThought::new(tid).content(vec![ContentBlock::from(text)]),
                            ));
                        }
                    }
                    "text" => {
                        if let Some(text) = part.data.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            updates.push(SessionUpdate::AgentMessage(
                                AgentMessage::new(msg.id.as_str())
                                    .content(vec![ContentBlock::from(text)]),
                            ));
                        }
                    }
                    "tool" => {
                        let Some(call_id) = part.data.get("call_id").and_then(Value::as_str) else {
                            continue;
                        };
                        let name = part
                            .data
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool");
                        let input = part.data.get("input").cloned().unwrap_or_else(|| json!({}));
                        let status = match part.data.get("status").and_then(Value::as_str) {
                            Some("completed") => ToolCallStatus::Completed,
                            Some("error") => {
                                if is_cancelled_tool_error(&part.data) {
                                    ToolCallStatus::Cancelled
                                } else {
                                    ToolCallStatus::Failed
                                }
                            }
                            Some("pending") => ToolCallStatus::Pending,
                            _ => ToolCallStatus::InProgress,
                        };

                        if matches!(
                            status,
                            ToolCallStatus::Completed
                                | ToolCallStatus::Failed
                                | ToolCallStatus::Cancelled
                        ) {
                            updates.extend(completed_tool_updates(
                                name,
                                call_id,
                                &input,
                                &part.data,
                                status,
                                cwd,
                                true,
                                false,
                                tool_sessions.get(call_id).map(String::as_str),
                            ));
                        } else {
                            let mut tc = ToolCallUpdate::new(call_id)
                                .name(name)
                                .title(tool_title(name, &input))
                                .kind(tool_kind(name))
                                .status(status.clone())
                                .raw_input(input.clone());
                            if status == ToolCallStatus::InProgress
                                && is_foreground_shell(name, &input)
                            {
                                let tid = terminal_id_for_call(call_id);
                                let mut term =
                                    TerminalUpdate::new(tid.as_str()).cwd(cwd.to_path_buf());
                                if let Some(cmd) = input.get("command").and_then(Value::as_str) {
                                    term = term.command(cmd);
                                }
                                updates.push(SessionUpdate::TerminalUpdate(term));
                                tc = tc.content(vec![ToolCallContent::Terminal(Terminal::new(
                                    tid.as_str(),
                                ))]);
                            } else {
                                if let Some(child_sid) = tool_sessions.get(call_id) {
                                    tc = tc.content(vec![ToolCallContent::Session(
                                        SessionReference::new(child_sid.as_str()),
                                    )]);
                                }
                                let locations = tool_locations(&input, &part.data, cwd);
                                if !locations.is_empty() {
                                    tc = tc.locations(locations);
                                }
                            }
                            updates.push(SessionUpdate::ToolCallUpdate(tc));
                        }
                    }
                    _ => {}
                }
            }
        }
        "compaction" => {
            if let Some(blocks) = msg
                .data
                .get("acp_prompt")
                .and_then(|v| Vec::<ContentBlock>::deserialize(v).ok())
                .filter(|b| !b.is_empty())
            {
                updates.push(SessionUpdate::UserMessage(
                    UserMessage::new(user_message_id(msg)).content(blocks),
                ));
            }
            let summary = msg
                .parts
                .iter()
                .find_map(|p| p.data.get("text").and_then(Value::as_str))
                .or_else(|| msg.data.get("summary").and_then(Value::as_str))
                .unwrap_or("");
            let mut upd =
                CompactionUpdate::new(msg.id.as_str()).status(CompactionStatus::Completed);
            if !summary.is_empty() {
                upd = upd.summary(vec![ContentBlock::from(summary)]);
            }
            updates.push(SessionUpdate::CompactionUpdate(upd));
        }
        _ => {}
    }
    updates
}

#[cfg(test)]
mod tests {
    use agent_client_protocol_schema::v2::{
        AudioContent, DiffChangeOperation, DiffPatchFormat, EmbeddedResource, ErrorCode,
        ImageContent, TextResourceContents,
    };

    use super::*;

    #[test]
    fn replays_legacy_user_message_from_parts() {
        let msg = Message {
            id: "msg_1".into(),
            session_id: "session_1".into(),
            role: "user".into(),
            data: json!({ "request_id": "acp:old" }),
            created: 0,
            parts: vec![plasma_store::Part {
                id: "part_1".into(),
                kind: "text".into(),
                data: json!({ "text": "old prompt" }),
                updated: 0,
            }],
        };
        let updates = replay_message(&msg, Path::new("/workspace"), &HashMap::new());
        assert_eq!(
            updates,
            vec![SessionUpdate::UserMessage(
                UserMessage::new("usr_acp:old").content(vec![ContentBlock::from("old prompt")])
            )]
        );
    }

    #[test]
    fn formats_rfc3339_utc_timestamps() {
        assert_eq!(format_rfc3339_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_rfc3339_ms(1_709_210_096_789),
            "2024-02-29T12:34:56.789Z"
        );
    }

    #[test]
    fn builds_git_patch_diff_with_unprefixed_absolute_paths_and_quoting() {
        let raw = "--- /tmp/my dir/a.txt\n+++ /tmp/my dir/a.txt\n@@ -1,1 +1,1 @@\n-old\n+new\n";
        let diff =
            build_acp_diff("edit", Path::new("/tmp/my dir/a.txt"), raw).expect("diff should build");
        assert!(matches!(
            &diff.changes[0].operation,
            DiffChangeOperation::Modify(p) if p.path.0 == Path::new("/tmp/my dir/a.txt")
        ));
        let patch = diff.patch.expect("patch text");
        assert_eq!(patch.format, DiffPatchFormat::GitPatch);
        assert!(
            patch
                .text
                .starts_with("diff --git \"/tmp/my dir/a.txt\" \"/tmp/my dir/a.txt\"\n")
        );
        assert!(
            patch
                .text
                .contains("--- \"/tmp/my dir/a.txt\"\n+++ \"/tmp/my dir/a.txt\"\n")
        );
    }

    #[tokio::test]
    async fn prompt_conversion_accepts_text_resources_and_images_and_rejects_audio() {
        let embedded = ContentBlock::Resource(EmbeddedResource::new(
            EmbeddedResourceResource::TextResourceContents(TextResourceContents::new(
                "fn main() {}",
                "file:///workspace/src/main.rs",
            )),
        ));
        let (text, files, images) =
            prompt_to_plasma(&[ContentBlock::from("Explain this"), embedded])
                .await
                .expect("valid");
        assert_eq!(text, "Explain this");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].text, "fn main() {}");
        assert!(images.is_empty());

        let (text, files, images) =
            prompt_to_plasma(&[ContentBlock::Image(ImageContent::new("AA==", "image/png"))])
                .await
                .expect("image accepted");
        assert_eq!(text, "Please inspect the attached images.");
        assert!(files.is_empty());
        assert_eq!(
            images,
            vec![Image {
                media_type: "image/png".into(),
                data: "AA==".into()
            }]
        );

        for bad in [
            ImageContent::new("", "image/png"),
            ImageContent::new("AA==", "text/plain"),
        ] {
            let err = prompt_to_plasma(&[ContentBlock::from("look"), ContentBlock::Image(bad)])
                .await
                .expect_err("malformed image must be rejected");
            assert_eq!(err.code, ErrorCode::InvalidParams);
        }

        let err = prompt_to_plasma(&[ContentBlock::Audio(AudioContent::new("AA==", "audio/wav"))])
            .await
            .expect_err("audio must be rejected");
        assert_eq!(err.code, ErrorCode::InvalidParams);

        let empty_err = prompt_to_plasma(&[ContentBlock::from("   ")])
            .await
            .expect_err("whitespace-only prompt must be rejected");
        assert_eq!(empty_err.code, ErrorCode::InvalidParams);
    }

    #[test]
    fn parse_bg_shell_exit_handles_exit_codes_and_signals() {
        let task_with = |status: &str, error: Option<&str>| Task {
            id: "task_1".into(),
            parent_id: "ses_1".into(),
            session_id: String::new(),
            agent: None,
            slug: None,
            kind: "shell".into(),
            title: "cmd".into(),
            prompt: "cmd".into(),
            model: None,
            background: true,
            status: status.into(),
            attempt: 1,
            result: None,
            error: error.map(str::to_owned),
            log: None,
            call_id: None,
            worktree: None,
            created: 0,
            updated: 0,
            started: None,
            completed: None,
            stats: None,
        };

        let s42 = parse_bg_shell_exit(&task_with("failed", Some("exit 42")));
        assert_eq!(s42.exit_code, Some(42));
        assert_eq!(s42.signal, None);

        let s127 = parse_bg_shell_exit(&task_with("failed", Some("exit code 127")));
        assert_eq!(s127.exit_code, Some(127));
        assert_eq!(s127.signal, None);

        let generic_sig = parse_bg_shell_exit(&task_with("failed", Some("killed by a signal")));
        assert_eq!(generic_sig.exit_code, None);
        assert_eq!(generic_sig.signal, None);

        let sig9 = parse_bg_shell_exit(&task_with("failed", Some("killed by signal 9")));
        assert_eq!(sig9.exit_code, None);
        assert_eq!(sig9.signal.as_deref(), Some("SIGKILL"));

        let sigterm = parse_bg_shell_exit(&task_with("failed", Some("killed by SIGTERM.")));
        assert_eq!(sigterm.exit_code, None);
        assert_eq!(sigterm.signal.as_deref(), Some("SIGTERM"));
    }

    #[test]
    fn completed_tool_updates_preserves_session_ref_and_bg_terminal_id() {
        let updates = completed_tool_updates(
            "agent",
            "call_a",
            &json!({ "description": "worker", "prompt": "hi" }),
            &json!({ "output": "done" }),
            ToolCallStatus::Completed,
            Path::new("/tmp"),
            false,
            true,
            Some("ses_child_1"),
        );
        assert_eq!(updates.len(), 1);
        let SessionUpdate::ToolCallUpdate(tc) = &updates[0] else {
            panic!("expected ToolCallUpdate");
        };
        let content = tc.content.value().expect("content");
        assert!(content.iter().any(|c| matches!(
            c,
            ToolCallContent::Session(sr) if sr.session_id.0.as_ref() == "ses_child_1"
        )));

        let bg = completed_tool_updates(
            "shell",
            "call_b",
            &json!({ "command": "sleep 5", "run_in_background": true }),
            &json!({ "output": "Running...", "metadata": { "task_id": "task_bg_9" } }),
            ToolCallStatus::Completed,
            Path::new("/tmp"),
            false,
            true,
            None,
        );
        assert_eq!(
            bg.len(),
            1,
            "must not emit phantom foreground TerminalUpdate"
        );
        let SessionUpdate::ToolCallUpdate(tc) = &bg[0] else {
            panic!("expected ToolCallUpdate");
        };
        let content = tc.content.value().expect("content");
        assert!(content.iter().any(|c| matches!(
            c,
            ToolCallContent::Terminal(t) if t.terminal_id.0.as_ref() == "task_bg_9"
        )));
    }

    #[test]
    fn cancelled_tool_errors_report_cancelled_on_replay() {
        assert!(is_cancelled_tool_error(
            &json!({ "metadata": { "cancelled": true } })
        ));
        assert!(is_cancelled_tool_error(
            &json!({ "metadata": { "aborted": true } })
        ));
        assert!(!is_cancelled_tool_error(
            &json!({ "metadata": { "cancelled": false, "aborted": false } })
        ));
        assert!(!is_cancelled_tool_error(&json!({})));

        let msg = Message {
            id: "msg_a".into(),
            session_id: "ses_1".into(),
            role: "assistant".into(),
            data: json!({}),
            created: 0,
            parts: vec![
                plasma_store::Part {
                    id: "p1".into(),
                    kind: "tool".into(),
                    data: json!({
                        "call_id": "call_cancelled",
                        "name": "read",
                        "input": { "path": "a.txt" },
                        "status": "error",
                        "output": "interrupted",
                        "metadata": { "cancelled": true }
                    }),
                    updated: 0,
                },
                plasma_store::Part {
                    id: "p2".into(),
                    kind: "tool".into(),
                    data: json!({
                        "call_id": "call_aborted",
                        "name": "read",
                        "input": { "path": "b.txt" },
                        "status": "error",
                        "output": "aborted",
                        "metadata": { "aborted": true }
                    }),
                    updated: 0,
                },
                plasma_store::Part {
                    id: "p3".into(),
                    kind: "tool".into(),
                    data: json!({
                        "call_id": "call_failed",
                        "name": "read",
                        "input": { "path": "c.txt" },
                        "status": "error",
                        "output": "not found",
                        "metadata": {}
                    }),
                    updated: 0,
                },
            ],
        };

        let updates = replay_message(&msg, Path::new("/workspace"), &HashMap::new());
        let status_for = |call_id: &str| {
            updates.iter().find_map(|u| match u {
                SessionUpdate::ToolCallUpdate(tc) if tc.tool_call_id.0.as_ref() == call_id => {
                    tc.status.value().cloned()
                }
                _ => None,
            })
        };
        assert_eq!(
            status_for("call_cancelled"),
            Some(ToolCallStatus::Cancelled)
        );
        assert_eq!(status_for("call_aborted"), Some(ToolCallStatus::Cancelled));
        assert_eq!(status_for("call_failed"), Some(ToolCallStatus::Failed));
    }

    #[test]
    fn replay_in_progress_background_shell_omits_foreground_terminal() {
        let bg_input = json!({ "command": "sleep 10", "run_in_background": true });
        let fg_input = json!({ "command": "sleep 10" });
        assert!(!is_foreground_shell("shell", &bg_input));
        assert!(is_foreground_shell("shell", &fg_input));

        let bg_msg = Message {
            id: "msg_bg".into(),
            session_id: "ses_1".into(),
            role: "assistant".into(),
            data: json!({}),
            created: 0,
            parts: vec![plasma_store::Part {
                id: "p_bg".into(),
                kind: "tool".into(),
                data: json!({
                    "call_id": "call_bg",
                    "name": "shell",
                    "input": bg_input,
                    "status": "running"
                }),
                updated: 0,
            }],
        };

        let bg_updates = replay_message(&bg_msg, Path::new("/workspace"), &HashMap::new());
        assert_eq!(bg_updates.len(), 1);
        let SessionUpdate::ToolCallUpdate(tc) = &bg_updates[0] else {
            panic!("expected only ToolCallUpdate for in-progress background shell");
        };
        assert_eq!(tc.tool_call_id.0.as_ref(), "call_bg");
        assert_eq!(tc.status.value(), Some(&ToolCallStatus::InProgress));
        assert!(tc.content.value().is_none());

        let fg_msg = Message {
            id: "msg_fg".into(),
            session_id: "ses_1".into(),
            role: "assistant".into(),
            data: json!({}),
            created: 0,
            parts: vec![plasma_store::Part {
                id: "p_fg".into(),
                kind: "tool".into(),
                data: json!({
                    "call_id": "call_fg",
                    "name": "shell",
                    "input": fg_input,
                    "status": "running"
                }),
                updated: 0,
            }],
        };

        let fg_updates = replay_message(&fg_msg, Path::new("/workspace"), &HashMap::new());
        assert_eq!(fg_updates.len(), 2);
        assert!(matches!(
            &fg_updates[0],
            SessionUpdate::TerminalUpdate(t) if t.terminal_id.0.as_ref() == "term_call_fg"
        ));
        assert!(matches!(
            &fg_updates[1],
            SessionUpdate::ToolCallUpdate(tc)
                if tc.tool_call_id.0.as_ref() == "call_fg"
                    && tc.content.value().is_some_and(|cs| cs.iter().any(|c| matches!(
                        c,
                        ToolCallContent::Terminal(t) if t.terminal_id.0.as_ref() == "term_call_fg"
                    )))
        ));
    }
}
