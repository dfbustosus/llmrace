//! Deterministic in-process mock token stream for offline tests and demos.

use super::decode::InputUsage;
use super::StreamEvent;
use crate::error::Result;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

/// Deterministic token stream used by the mock provider.
pub struct MockStream {
    n_tokens: usize,
    emitted: usize,
    delay: Duration,
    start: Option<tokio::time::Instant>,
    sleep: Option<std::panic::AssertUnwindSafe<Pin<Box<tokio::time::Sleep>>>>,
    usage_sent: bool,
}

impl MockStream {
    pub(in crate::provider) fn new(delay: Duration, n_tokens: usize) -> Self {
        MockStream {
            n_tokens,
            emitted: 0,
            delay,
            start: None,
            sleep: None,
            usage_sent: false,
        }
    }
}

impl futures_util::Stream for MockStream {
    type Item = Result<StreamEvent>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<Option<Self::Item>> {
        if self.emitted >= self.n_tokens {
            if self.usage_sent {
                return Poll::Ready(None);
            }
            self.usage_sent = true;
            return Poll::Ready(Some(Ok(InputUsage::empty().into_event(
                None,
                None,
                Some(self.n_tokens as u64),
            ))));
        }
        let start = *self.start.get_or_insert_with(tokio::time::Instant::now);
        let step = self
            .delay
            .saturating_mul(u32::try_from(self.emitted).unwrap_or(u32::MAX))
            .saturating_add(self.delay);
        let target = start + step;
        if let Some(sleep) = self.sleep.as_mut() {
            if sleep.0.deadline() != target {
                sleep.0.as_mut().reset(target);
            }
        } else {
            self.sleep = Some(std::panic::AssertUnwindSafe(Box::pin(
                tokio::time::sleep_until(target),
            )));
        }
        if let Some(sleep) = self.sleep.as_mut() {
            if std::future::Future::poll(sleep.0.as_mut(), cx).is_pending() {
                return Poll::Pending;
            }
        }
        self.emitted += 1;
        Poll::Ready(Some(Ok(InputUsage::empty().into_event(
            Some("token ".to_string()),
            None,
            None,
        ))))
    }
}
