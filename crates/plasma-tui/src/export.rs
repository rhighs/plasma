//! `/export`: the session transcript as Markdown or JSON in the temporary
//! directory.

use plasma_protocol::{AssistantPart, SessionExport, SessionMessage, ToolState};
use plasma_tui_core::ExportFormat;
use std::path::PathBuf;

/// Write the export and return where it landed.
pub fn write(
    session_id: &str,
    export: &SessionExport,
    format: ExportFormat,
) -> Result<PathBuf, String> {
    let (extension, text) = match format {
        ExportFormat::Markdown => ("md", markdown(export)),
        ExportFormat::Json => (
            "json",
            serde_json::to_string_pretty(&serde_json::json!({
                "info": export.info,
                "messages": export.messages,
            }))
            .map_err(|error| format!("could not encode the export: {error}"))?,
        ),
    };
    let path = std::env::temp_dir().join(format!("plasma-{session_id}.{extension}"));
    std::fs::write(&path, text)
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    Ok(path)
}

/// The transcript as Markdown: prompts, replies, reasoning as quotes and one
/// line per tool call. A message kind this client does not know is skipped.
pub fn markdown(export: &SessionExport) -> String {
    let title = export
        .info
        .get("title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Session");
    let mut out = format!("# {title}\n");
    for value in &export.messages {
        let Ok(message) = serde_json::from_value::<SessionMessage>(value.clone()) else {
            continue;
        };
        match message {
            SessionMessage::User(user) => {
                out.push_str(&format!("\n## User\n\n{}\n", user.text));
            }
            SessionMessage::Assistant(assistant) => {
                out.push_str("\n## Assistant\n");
                for part in assistant.content {
                    match part {
                        AssistantPart::Text { text } => out.push_str(&format!("\n{text}\n")),
                        AssistantPart::Reasoning {
                            hidden: Some(true), ..
                        } => {}
                        AssistantPart::Reasoning { text, .. } => {
                            let quoted: Vec<String> =
                                text.lines().map(|line| format!("> {line}")).collect();
                            out.push_str(&format!("\n{}\n", quoted.join("\n")));
                        }
                        AssistantPart::Tool { name, state, .. } => {
                            let status = match state {
                                ToolState::Streaming { .. } | ToolState::Running { .. } => {
                                    "running"
                                }
                                ToolState::Completed { .. } => "done",
                                ToolState::Error { .. } => "failed",
                            };
                            out.push_str(&format!("\n- tool `{name}`: {status}\n"));
                        }
                    }
                }
            }
            SessionMessage::System(system) => {
                out.push_str(&format!("\n## System\n\n{}\n", system.text));
            }
            SessionMessage::Synthetic(synthetic) => {
                let heading = synthetic.description.as_deref().unwrap_or("Synthetic");
                out.push_str(&format!("\n## {heading}\n\n{}\n", synthetic.text));
            }
            SessionMessage::Shell(shell) => {
                out.push_str(&format!("\n## Shell\n\n```\n$ {}\n```\n", shell.command));
            }
            SessionMessage::Compaction(compaction) => {
                if let Some(summary) = compaction.summary {
                    out.push_str(&format!("\n## Compaction\n\n{summary}\n"));
                }
            }
            _ => {}
        }
    }
    out
}
