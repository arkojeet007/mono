// SPDX-License-Identifier: MPL-2.0

use std::time::Duration;

use koru_session_protocol::{AgentEvent, ErrorCode};

use crate::stream::{PushError, Queue};
use crate::{BoundedStream, StreamReadError};

use super::{ProviderDiagnostic, ProviderFailure, ProviderStage};

/// Keep the original text length paired with the bounded tool event even
/// when multiple calls finish before the worker drains the queue. This
/// measurement stays local to the adapter and its consumer.
#[derive(Default)]
pub(super) struct AdapterEvents {
    queue: std::collections::VecDeque<(AgentEvent, Option<u64>)>,
    pub last_tool_bytes: Option<u64>,
}

impl AdapterEvents {
    pub fn len(&self) -> usize {
        self.queue.len()
    }
    pub fn push_back(&mut self, event: AgentEvent) {
        self.queue.push_back((event, None));
    }
    pub fn mark_tool_size(&mut self, bytes: Option<u64>) {
        if let Some((_, size)) = self.queue.back_mut() {
            *size = bytes;
        }
    }
    pub fn pop_front(&mut self) -> Option<AgentEvent> {
        let (event, bytes) = self.queue.pop_front()?;
        self.last_tool_bytes = bytes;
        Some(event)
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&AgentEvent) -> bool) {
        self.queue.retain(|(event, _)| keep(event));
    }
    #[cfg(test)]
    pub fn clear(&mut self) {
        self.queue.clear();
    }
    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &AgentEvent> {
        self.queue.iter().map(|(event, _)| event)
    }
}

#[derive(Clone)]
pub struct ProviderEventSender {
    queue: Queue<AgentEvent>,
}

pub struct ProviderEventReceiver {
    stream: BoundedStream<AgentEvent>,
}

pub fn provider_event_queue(
    capacity: usize,
) -> Result<(ProviderEventSender, ProviderEventReceiver), ProviderFailure> {
    if capacity == 0 {
        return Err(ProviderFailure::new(
            ErrorCode::InvalidRequest,
            ProviderStage::Initialize,
            ProviderDiagnostic::InvalidInput,
        ));
    }
    let (queue, stream) = Queue::new(capacity);
    Ok((
        ProviderEventSender { queue },
        ProviderEventReceiver { stream },
    ))
}

impl ProviderEventSender {
    /// Never blocks the provider reader. The owning adapter may coalesce a
    /// text delta before retrying; otherwise full capacity is explicit.
    pub fn try_send(&self, event: AgentEvent) -> Result<usize, ProviderFailure> {
        self.queue.try_push(event).map_err(|error| match error {
            PushError::Full(_) => ProviderFailure::new(
                ErrorCode::Backpressure,
                ProviderStage::Read,
                ProviderDiagnostic::Backpressure,
            ),
            PushError::Closed(_) => ProviderFailure::new(
                ErrorCode::ProviderUnavailable,
                ProviderStage::Read,
                ProviderDiagnostic::UnexpectedExit,
            ),
        })
    }

    pub fn close(&self) {
        self.queue.close();
    }
}

impl ProviderEventReceiver {
    pub fn try_recv(&self) -> Result<Option<AgentEvent>, ProviderFailure> {
        match self.stream.try_recv() {
            Ok(event) => Ok(Some(event)),
            Err(StreamReadError::Empty) => Ok(None),
            Err(StreamReadError::Closed) => Err(closed()),
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Option<AgentEvent>, ProviderFailure> {
        match self.stream.recv_timeout(timeout) {
            Ok(event) => Ok(Some(event)),
            Err(StreamReadError::Empty) => Ok(None),
            Err(StreamReadError::Closed) => Err(closed()),
        }
    }
}

fn closed() -> ProviderFailure {
    ProviderFailure::new(
        ErrorCode::ProviderUnavailable,
        ProviderStage::Read,
        ProviderDiagnostic::UnexpectedExit,
    )
}
