use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rquickjs::{Context, Ctx, Function, Object, Runtime, Value};
use tokio::sync::mpsc::UnboundedSender;

const SLICE: Duration = Duration::from_secs(30);
const PRELUDE: &str = include_str!("prelude.js");
const PLAIN_JS: &str = "Workflow scripts must be plain JavaScript — common causes are TypeScript syntax (type annotations, interfaces, generics) and broken string quoting or escaping.";

/// What the script thread asks of the driver.
#[derive(Debug)]
pub(crate) enum Msg {
    Call {
        id: u32,
        prompt: String,
        opts: String,
    },
    Phase(String),
    Log(String),
    Done(Result<String, String>),
}

/// An `agent()` outcome sent back to the script: JSON on success, an error message otherwise.
#[derive(Debug)]
pub(crate) struct Settle {
    pub id: u32,
    pub res: Result<String, String>,
}

/// Runs `body` on its own thread, since a QuickJS runtime is neither `Send` nor `Sync`. The thread exits when the
/// script finishes and the driver drops its `Settle` sender.
pub(crate) fn spawn(
    body: String,
    args: String,
    spent: f64,
    tx: UnboundedSender<Msg>,
    rx: mpsc::Receiver<Settle>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("plasma-workflow".into())
        .spawn(move || {
            if let Err(e) = drive(&body, &args, spent, &tx, &rx) {
                let _ = tx.send(Msg::Done(Err(e)));
            }
        })
}

/// Compiles `body` without running it, so a broken script is rejected before a run starts.
pub(crate) fn check(body: &str) -> Result<(), String> {
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    let cx = Context::full(&rt).map_err(|e| e.to_string())?;
    cx.with(|ctx| {
        eval(
            &ctx,
            &format!("(async function _check() {{'use strict';\n{body}\n}})"),
        )
    })
}

/// Evaluates a `meta` object literal to JSON.
pub(crate) fn literal(src: &str) -> Result<String, String> {
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    deadline(&rt);
    let cx = Context::full(&rt).map_err(|e| e.to_string())?;
    cx.with(|ctx| {
        ctx.eval::<String, _>(format!("JSON.stringify(({src}))"))
            .map_err(|_| describe(&ctx.catch()))
    })
}

fn drive(
    body: &str,
    args: &str,
    spent: f64,
    tx: &UnboundedSender<Msg>,
    rx: &mpsc::Receiver<Settle>,
) -> Result<(), String> {
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(512 << 20);
    rt.set_max_stack_size(1 << 20);
    let until = deadline(&rt);
    let cx = Context::full(&rt).map_err(|e| e.to_string())?;
    cx.with(|ctx| -> Result<(), String> {
        install(&ctx, args, spent, tx).map_err(|e| e.to_string())?;
        until.set(Instant::now() + SLICE);
        eval(&ctx, PRELUDE)?;
        eval(
            &ctx,
            &format!("__start(async () => {{'use strict';\n{body}\n}})"),
        )
    })?;
    loop {
        while rt.is_job_pending() {
            until.set(Instant::now() + SLICE);
            if let Err(e) = rt.execute_pending_job() {
                return Err(e.0.with(|ctx| describe(&ctx.catch())));
            }
        }
        let Ok(s) = rx.recv() else { return Ok(()) };
        cx.with(|ctx| -> Result<(), String> {
            let settle: Function = ctx.globals().get("__settle").map_err(|e| e.to_string())?;
            let (ok, payload) = match s.res {
                Ok(v) => (true, v),
                Err(e) => (false, e),
            };
            settle
                .call::<_, ()>((s.id, ok, payload))
                .map_err(|_| describe(&ctx.catch()))
        })?;
    }
}

fn install<'js>(
    ctx: &Ctx<'js>,
    args: &str,
    spent: f64,
    tx: &UnboundedSender<Msg>,
) -> rquickjs::Result<()> {
    let host = Object::new(ctx.clone())?;
    let t = tx.clone();
    host.set(
        "call",
        Function::new(ctx.clone(), move |id: u32, prompt: String, opts: String| {
            let _ = t.send(Msg::Call { id, prompt, opts });
        })?,
    )?;
    let t = tx.clone();
    host.set(
        "phase",
        Function::new(ctx.clone(), move |title: String| {
            let _ = t.send(Msg::Phase(title));
        })?,
    )?;
    let t = tx.clone();
    host.set(
        "log",
        Function::new(ctx.clone(), move |text: String| {
            let _ = t.send(Msg::Log(text));
        })?,
    )?;
    let t = tx.clone();
    host.set(
        "done",
        Function::new(ctx.clone(), move |ok: bool, payload: String| {
            let _ = t.send(Msg::Done(if ok { Ok(payload) } else { Err(payload) }));
        })?,
    )?;
    host.set("spent", Function::new(ctx.clone(), move || spent)?)?;
    ctx.globals().set("__host", host)?;
    ctx.globals().set("__args", args)?;
    Ok(())
}

fn eval(ctx: &Ctx<'_>, src: &str) -> Result<(), String> {
    ctx.eval::<(), _>(src).map_err(|_| {
        let e = describe(&ctx.catch());
        if e.starts_with("SyntaxError") {
            format!("{e}\n{PLAIN_JS}")
        } else {
            e
        }
    })
}

/// Stops a synchronous slice that runs past its deadline.
fn deadline(rt: &Runtime) -> Rc<Cell<Instant>> {
    let until = Rc::new(Cell::new(Instant::now() + SLICE));
    let u = Rc::clone(&until);
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > u.get())));
    until
}

fn describe(v: &Value<'_>) -> String {
    let Some(e) = v.as_exception() else {
        return v
            .as_string()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_else(|| "the script threw a non-error value".into());
    };
    let name = e
        .get::<_, Option<String>>("name")
        .ok()
        .flatten()
        .unwrap_or_else(|| "Error".into());
    let head = format!("{name}: {}", e.message().unwrap_or_default());
    match e.stack().filter(|s| !s.is_empty()) {
        Some(s) => format!("{head}\n{s}"),
        None => head,
    }
}
