use std::future::Future;
use std::pin::Pin;

use tokio::sync::mpsc;

use crate::{Error, Event, Result};

type Subscription = mpsc::Receiver<Event>;
type Open = dyn Fn() -> Pin<Box<dyn Future<Output = Result<Subscription>> + Send>> + Send + Sync;

pub struct EventClient {
    open: Box<Open>,
    subscription: Option<Subscription>,
}

impl EventClient {
    pub fn new<F>(open: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<Subscription>> + Send + 'static,
    {
        Self {
            open: Box::new(move || Box::pin(open())),
            subscription: None,
        }
    }

    pub async fn subscribe(&mut self) -> Result<()> {
        self.subscription = Some((self.open)().await?);
        Ok(())
    }

    pub async fn next(&mut self) -> Result<Event> {
        let Some(subscription) = self.subscription.as_mut() else {
            return Err(Error::Retryable("not subscribed to local events".into()));
        };
        let Some(event) = subscription.recv().await else {
            self.subscription = None;
            return Err(Error::Retryable("local event subscription closed".into()));
        };
        Ok(event)
    }
}
