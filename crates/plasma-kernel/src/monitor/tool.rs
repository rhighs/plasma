use std::io;
use std::path::Path;

use plasma_provider::Tool;
use plasma_tools::{Error, Output};
use serde::Deserialize;
use serde_json::{Value, json};

use super::jobs_api;
use crate::Kernel;

pub(crate) const NAME: &str = "monitor";

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.into(),
        description: "Start a recurring check with name, seconds, program and optional literal args. It runs in this session's directory after exit and sends changed output here. List this session's checks or stop one by name.".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["start", "list", "stop"] },
                "name": { "type": "string", "pattern": "^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$" },
                "seconds": { "type": "integer", "minimum": 1, "maximum": i32::MAX },
                "program": { "type": "string", "minLength": 1 },
                "args": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Call {
    Start {
        name: String,
        seconds: i32,
        program: String,
        #[serde(default)]
        args: Vec<String>,
    },
    List {},
    Stop {
        name: String,
    },
}

impl Call {
    fn parse(input: &Value) -> Result<Self, Error> {
        let call = Self::deserialize(input).map_err(|e| Error::Args(e.to_string()))?;
        if let Self::Start { name, .. } | Self::Stop { name } = &call
            && !jobs_api::valid(name)
        {
            return Err(Error::Args(
                "name must match [A-Za-z0-9][A-Za-z0-9_-]{0,63}".into(),
            ));
        }
        if let Self::Start {
            seconds,
            program,
            args,
            ..
        } = &call
        {
            if *seconds < 1 {
                return Err(Error::Args("seconds must be positive".into()));
            }
            if program.trim().is_empty()
                || program.contains('\0')
                || args.iter().any(|a| a.contains('\0'))
            {
                return Err(Error::Args(
                    "provide a nonblank program and NUL-free program/args".into(),
                ));
            }
        }
        Ok(call)
    }

    fn execute(self, data: &Path, sid: &str, dir: &Path) -> io::Result<String> {
        match self {
            Self::Start {
                name,
                seconds,
                program,
                args,
            } => {
                jobs_api::add(data, sid, dir, &name, seconds, &program, &args)?;
                Ok(format!("Started {name} every {seconds}s."))
            }
            Self::List {} => {
                let rows = jobs_api::list(data, sid)?;
                if rows.is_empty() {
                    return Ok("No monitors in this session.".into());
                }
                Ok(rows
                    .into_iter()
                    .map(|(name, detail)| format!("{name}\t{detail}"))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            Self::Stop { name } => {
                jobs_api::remove(data, sid, &name)?;
                Ok(format!("Stopped {name}."))
            }
        }
    }
}

impl Kernel {
    pub(crate) async fn monitor_tool(
        &self,
        sid: &str,
        dir: &Path,
        input: &Value,
    ) -> Result<Output, Error> {
        self.require_host("monitors")
            .map_err(|e| Error::Denied(e.to_string()))?;
        let call = Call::parse(input)?;
        let (data, sid, dir) = (self.inner.dir.clone(), sid.to_owned(), dir.to_owned());
        let text = tokio::task::spawn_blocking(move || call.execute(&data, &sid, &dir))
            .await
            .map_err(|e| Error::Failed(e.to_string()))?
            .map_err(|e| Error::Failed(e.to_string()))?;
        Ok(Output {
            text,
            ..Output::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_rejects_malformed_and_scope_overriding_calls() {
        let start = json!({"action":"start", "name":"watch", "seconds":1, "program":"printf"});
        for (field, value) in [
            ("name", json!("../other")),
            ("seconds", json!(0)),
            ("seconds", json!(-1)),
            ("seconds", json!(1.5)),
            ("seconds", json!(2_147_483_648u32)),
            ("seconds", json!("1")),
            ("program", json!(" ")),
            ("program", json!("a\0b")),
            ("args", json!("not argv")),
            ("args", json!([1])),
            ("args", json!(["\0"])),
            ("sid", json!("other")),
            ("dir", json!("/")),
            ("data", json!("/")),
        ] {
            let mut input = start.clone();
            input[field] = value;
            assert!(Call::parse(&input).is_err(), "{input}");
        }
        for input in [
            json!({"action":"stop"}),
            json!({"action":"list","name":"other"}),
            json!({"action":"start","command":"echo hi"}),
        ] {
            assert!(Call::parse(&input).is_err(), "{input}");
        }
    }

    #[test]
    fn monitor_keeps_literal_arguments() {
        let input = json!({"action":"start", "name":"m", "seconds":1, "program":"my program", "args":["a b", "$(pwd)", "*"]});
        assert!(
            matches!(Call::parse(&input), Ok(Call::Start { program, args, .. }) if program == "my program" && args == ["a b", "$(pwd)", "*"])
        );
    }
}
