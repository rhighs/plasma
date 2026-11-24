use serde::Deserialize;
use serde_json::Value;

use crate::permission::ask;
use crate::{Ctx, Error, Output, Reply, Request};

#[derive(Deserialize)]
struct Args {
    questions: Vec<Question>,
}

#[derive(Deserialize)]
struct Question {
    question: String,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    multiple: bool,
}

pub const MAX_QUESTIONS: usize = 8;
pub const MAX_TEXT: usize = 500;
pub const MAX_OPTIONS: usize = 16;
pub const MAX_OPTION: usize = 200;

/// The validated arguments go to the caller as-is; the answer comes back as
pub(crate) async fn ask_user(args: Value, ctx: &Ctx) -> Result<Output, Error> {
    let parsed: Args =
        serde_json::from_value(args.clone()).map_err(|err| Error::Args(err.to_string()))?;
    if parsed.questions.is_empty() {
        return Err(Error::Args("questions must not be empty".into()));
    }
    if parsed
        .questions
        .iter()
        .any(|q| q.question.trim().is_empty() || (q.multiple && q.options.is_empty()))
    {
        return Err(Error::Args(
            "each question needs text, and multiple needs options".into(),
        ));
    }
    if parsed.questions.len() > MAX_QUESTIONS
        || parsed.questions.iter().any(|q| {
            q.question.chars().count() > MAX_TEXT
                || q.options.len() > MAX_OPTIONS
                || q.options.iter().any(|o| o.chars().count() > MAX_OPTION)
        })
    {
        return Err(Error::Args(format!(
            "at most {MAX_QUESTIONS} questions of {MAX_TEXT} characters, {MAX_OPTIONS} options of {MAX_OPTION}"
        )));
    }
    match ask(ctx, Request::Question(args)).await? {
        Reply::Posted(_) => Ok(Output {
            text: "Question posted. The answer arrives later as a message; continue other work."
                .to_owned(),
            ..Output::default()
        }),
        Reply::Answer(answer) => Ok(Output {
            text: answer.to_string(),
            ..Output::default()
        }),
        Reply::Cancel => Err(Error::Cancelled),
        Reply::Deny(msg) => Err(Error::Denied(
            msg.unwrap_or_else(|| "the user declined to answer".into()),
        )),
        Reply::Allow => Err(Error::Failed("the question received no answer".into())),
    }
}
