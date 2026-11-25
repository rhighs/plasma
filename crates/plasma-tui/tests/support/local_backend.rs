use plasma_protocol::client::Backend;
use plasma_protocol::{Client, Result};
use serde_json::Value;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

#[derive(Debug)]
pub struct Call {
    pub operation: &'static str,
    pub params: Vec<String>,
    pub query: Vec<(String, String)>,
    pub body: Value,
}

#[derive(Default)]
struct State {
    calls: Vec<Call>,
    responses: VecDeque<Result<Value>>,
}

#[derive(Clone)]
pub struct RecordingBackend(Arc<Mutex<State>>);

impl RecordingBackend {
    pub fn new(responses: impl IntoIterator<Item = Result<Value>>) -> (Client, Self) {
        let backend = Self(Arc::new(Mutex::new(State {
            calls: Vec::new(),
            responses: responses.into_iter().collect(),
        })));
        (Client::new(backend.clone()), backend)
    }

    pub fn finish(self) -> Vec<Call> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        assert!(
            state.responses.is_empty(),
            "unused responses; calls: {:?}",
            state.calls
        );
        std::mem::take(&mut state.calls)
    }
}

impl Backend for RecordingBackend {
    fn call<'a>(
        &'a self,
        operation: &'static str,
        params: &'a [&str],
        query: &'a [(&str, String)],
        body: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        state.calls.push(Call {
            operation,
            params: params.iter().map(|value| (*value).to_owned()).collect(),
            query: query
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
            body,
        });
        let response = state.responses.pop_front();
        assert!(response.is_some(), "unexpected operation: {operation}");
        Box::pin(async move { response.unwrap_or(Ok(Value::Null)) })
    }
}
