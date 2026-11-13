use serde_json::{Value, json};
use tokio::sync::Semaphore;
use unicode_width::UnicodeWidthStr;

use crate::{Res, bad};

const MAX_SOURCE: usize = 2048;
const MAX_LINES: usize = 32;
static RENDERS: Semaphore = Semaphore::const_new(2);

pub async fn render(body: &Value) -> Res {
    let source = body
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("source must be a string"))?;
    let width = body
        .get("width")
        .and_then(Value::as_u64)
        .filter(|n| *n <= u16::MAX.into())
        .ok_or_else(|| bad("width must be an unsigned 16-bit integer"))?;
    let ascii = match body.get("ascii") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| bad("ascii must be a boolean"))?,
    };
    if source.len() > MAX_SOURCE
        || source.lines().count() > MAX_LINES
        || width == 0
        || source
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
        || source.contains("%%{")
        || source.trim_start().starts_with("---")
        || source.matches("--").count() > 32
        || source.matches(';').count() > 32
        || source.matches('>').count() > 64
        || source.matches('[').count() > 64
    {
        return Ok(json!({"data": null}));
    }
    let Ok(permit) = RENDERS.acquire().await else {
        return Ok(json!({"data": null}));
    };
    let source = source.to_owned();
    let data = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let kind = mmdflux::detect_diagram(&source)?;
        if !matches!(kind, "flowchart" | "sequence" | "state" | "class") {
            return None;
        }
        let format = if ascii {
            mmdflux::OutputFormat::Ascii
        } else {
            mmdflux::OutputFormat::Text
        };
        let text =
            mmdflux::render_diagram(&source, format, &mmdflux::RenderConfig::default()).ok()?;
        if text.len() > 64 * 1024
            || text.lines().count() > 256
            || text
                .lines()
                .any(|line| line.width() > width as usize || line.chars().any(char::is_control))
        {
            return None;
        }
        let lines: Vec<Value> = text.lines().map(|line| json!([{ "text": line }])).collect();
        Some(json!({ "kind": kind, "lines": lines }))
    })
    .await
    .ok()
    .flatten();
    Ok(json!({ "data": data }))
}
