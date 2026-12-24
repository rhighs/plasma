use std::collections::VecDeque;

use futures_util::{Stream, StreamExt};
use plasma_provider::{Delta, Error};

pub(crate) enum Item {
    Delta(Delta),
    Stopped(String),
}

pub(crate) struct StopStream<S> {
    src: S,
    stops: Vec<String>,
    held: String,
    ready: VecDeque<Item>,
    done: bool,
}

impl<S: Stream<Item = Result<Delta, Error>> + Unpin> StopStream<S> {
    pub fn new(src: S, stops: Vec<String>) -> Self {
        Self {
            src,
            stops,
            held: String::new(),
            ready: VecDeque::new(),
            done: false,
        }
    }

    pub async fn next(&mut self) -> Option<Result<Item, Error>> {
        loop {
            if let Some(item) = self.ready.pop_front() {
                return Some(Ok(item));
            }
            if self.done {
                return None;
            }
            match self.src.next().await {
                Some(Ok(Delta::Text(t))) if !self.stops.is_empty() => self.scan(&t),
                Some(Ok(d)) => {
                    if !matches!(d, Delta::Usage(_) | Delta::Finish(_)) {
                        self.release(self.held.len());
                    }
                    self.ready.push_back(Item::Delta(d));
                }
                Some(Err(e)) => return Some(Err(e)),
                None => {
                    self.done = true;
                    self.release(self.held.len());
                }
            }
        }
    }

    fn scan(&mut self, text: &str) {
        self.held.push_str(text);
        let first = self
            .stops
            .iter()
            .filter_map(|s| self.held.find(s.as_str()).map(|at| (at + s.len(), at, s)))
            .min();
        if let Some((_, at, seq)) = first {
            let seq = seq.clone();
            self.release(at);
            self.ready.push_back(Item::Stopped(seq));
            self.done = true;
            return;
        }
        let keep = self
            .held
            .char_indices()
            .map(|(i, _)| i)
            .find(|&i| self.stops.iter().any(|s| s.starts_with(&self.held[i..])))
            .unwrap_or(self.held.len());
        self.release(keep);
    }

    fn release(&mut self, end: usize) {
        if end > 0 {
            let text = self.held.drain(..end).collect();
            self.ready.push_back(Item::Delta(Delta::Text(text)));
        }
    }
}
