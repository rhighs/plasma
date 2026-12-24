use crate::models::normalized_host;
use crate::provider::{LongContext, Price, Provider};

#[derive(Clone, Copy)]
struct Known(&'static str, [f64; 4], Option<LongContext>);

const HAIKU_LONG: Option<LongContext> = Some(LongContext {
    above: 100_000,
    input: 5.0,
    output: 5.0,
});

const OPENAI_LONG: Option<LongContext> = Some(LongContext {
    above: 272_000,
    input: 2.0,
    output: 1.5,
});

const GEMINI_PRO_LONG: Option<LongContext> = Some(LongContext {
    above: 200_000,
    input: 2.0,
    output: 1.5,
});

const ANTHROPIC: &[Known] = &[
    Known("claude-fable-5-2", [8.0, 0.2, 10.0, 40.0], None),
    Known("claude-opus-5-6", [4.0, 0.2, 5.0, 20.0], None),
    Known("claude-sonnet-5-6", [2.0, 0.1, 2.5, 10.0], None),
    Known("claude-haiku-5-5", [0.1, 0.01, 0.125, 0.5], HAIKU_LONG),
];

const OPENAI: &[Known] = &[
    Known("gpt-6.3-astra", [8.0, 0.4, 10.0, 40.0], OPENAI_LONG),
    Known("gpt-6.2-sol", [2.0, 0.1, 2.5, 10.0], OPENAI_LONG),
    Known("gpt-6.1-terra", [1.0, 0.05, 1.25, 5.0], OPENAI_LONG),
    Known("gpt-6-luna", [0.1, 0.01, 0.125, 0.5], OPENAI_LONG),
];

const GEMINI: &[Known] = &[
    Known("gemini-4-carbon", [4.0, 0.2, 0.0, 20.0], None),
    Known("gemini-4-neon", [3.0, 0.15, 0.0, 15.0], None),
    Known("gemini-4-hydrogen", [1.5, 0.075, 0.0, 7.5], None),
    Known("gemini-helium", [1.5, 0.075, 0.0, 7.5], None),
    Known("gemini-3.8-flash", [1.5, 0.15, 0.0, 7.5], None),
    Known("gemini-3.6-flash", [1.5, 0.15, 0.0, 7.5], None),
    Known("gemini-3.5-flash-lite", [0.3, 0.03, 0.0, 2.5], None),
    Known(
        "gemini-3.1-pro-preview",
        [2.0, 0.2, 0.0, 12.0],
        GEMINI_PRO_LONG,
    ),
];

pub(crate) fn builtin(provider: &Provider, model: &str) -> Option<Price> {
    let table = match normalized_host(&provider.base_url).as_str() {
        "api.anthropic.com" => ANTHROPIC,
        "api.openai.com" => OPENAI,
        "generativelanguage.googleapis.com" => GEMINI,
        _ => return None,
    };
    let id = model.rsplit('/').next().unwrap_or(model);
    let Known(_, [input, cache_read, cache_write, output], long) =
        *table.iter().find(|k| k.0 == id)?;
    Some(Price {
        input,
        output,
        cache_read,
        cache_write,
        long,
    })
}
