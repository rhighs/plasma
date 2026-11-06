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

/// The validated arguments go to the caller as-is; the answer comes back as
/// JSON text. Cancel is a typed outcome, never a hang.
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
    match ask(ctx, Request::Question(args)).await? {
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
