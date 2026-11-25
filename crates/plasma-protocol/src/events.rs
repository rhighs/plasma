//! Typed event subscriptions to the local kernel adapter.

use std::future::Future;
use std::pin::Pin;

use tokio::sync::mpsc;

use crate::{Error, Event, Result};

type Subscription = mpsc::Receiver<(Event, Option<i64>)>;
type Open =
    dyn Fn(Option<i64>) -> Pin<Box<dyn Future<Output = Result<Subscription>> + Send>> + Send + Sync;

pub struct EventClient {
    open: Box<Open>,
    subscription: Option<Subscription>,
    cursor: Option<i64>,
}

impl EventClient {
    pub fn new<F>(open: impl Fn(Option<i64>) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<Subscription>> + Send + 'static,
    {
        Self {
            open: Box::new(move |after| Box::pin(open(after))),
            subscription: None,
            cursor: None,
        }
    }

    /// Subscribe from the current store head. The first event is `server.connected`.
    pub async fn subscribe(&mut self) -> Result<()> {
        self.open_at(None).await
    }

    /// Replay durable events after `cursor` before following live events.
    pub async fn subscribe_after(&mut self, cursor: i64) -> Result<()> {
        self.open_at(Some(cursor)).await
    }

    /// The latest durable stream position delivered to this subscriber.
    pub fn cursor(&self) -> Option<i64> {
        self.cursor
    }

    async fn open_at(&mut self, after: Option<i64>) -> Result<()> {
        self.subscription = None;
        self.cursor = None;
        self.subscription = Some((self.open)(after).await?);
        self.cursor = after;
        Ok(())
    }

    pub async fn next(&mut self) -> Result<Event> {
        let Some(subscription) = self.subscription.as_mut() else {
            return Err(Error::Retryable("not subscribed to local events".into()));
        };
        let Some((event, cursor)) = subscription.recv().await else {
            self.subscription = None;
            return Err(Error::Retryable("local event subscription closed".into()));
        };
        if cursor.is_some() {
            self.cursor = cursor;
        }
        Ok(event)
    }
}
