//! A dropped iterator destroys its exclusive turn. Return the worker only
//! after the consumer has received the validated stop and requested EOF.
use super::*;
use std::{cell::Cell, rc::Rc};

struct Active {
    wire: Wire,
    worker: relay::Handle,
    index: u64,
}
struct State<'a> {
    model: String,
    idle: Cell<Option<Active>>,
    live: Box<dyn Fn() -> bool + 'a>,
}

pub(super) struct Conversation<'a>(Rc<State<'a>>);
impl<'a> Conversation<'a> {
    pub(super) fn new(
        model: String,
        wire: Wire,
        worker: relay::Handle,
        live: impl Fn() -> bool + 'a,
    ) -> Self {
        Self(Rc::new(State {
            model,
            idle: Cell::new(Some(Active {
                wire,
                worker,
                index: 0,
            })),
            live: Box::new(live),
        }))
    }
    pub(super) fn begin(&self, body: Value, closed: Box<dyn Fn() -> bool>) -> Result<Events<'a>> {
        let mut active = self.0.idle.take().ok_or(Fault::Restricted)?;
        if body.get("model").and_then(Value::as_str) != Some(&self.0.model) || !(self.0.live)() {
            return Err(Fault::Changed);
        }
        active.wire.begin(active.index, &body, &mut || {
            !closed() && active.worker.live()
        })?;
        Ok(Events {
            state: self.0.clone(),
            active: Some(active),
            closed,
            pending: None,
            stopped: false,
        })
    }
    pub(super) fn finish(self) -> Result<()> {
        let mut active = self.0.idle.take().ok_or(Fault::Restricted)?;
        active.wire.close(active.index)?;
        active.worker.finish_chat()
    }
}
pub(super) struct Events<'a> {
    state: Rc<State<'a>>,
    active: Option<Active>,
    closed: Box<dyn Fn() -> bool>,
    pending: Option<std::vec::IntoIter<String>>,
    stopped: bool,
}
impl Iterator for Events<'_> {
    type Item = std::result::Result<Value, Denied>;
    fn next(&mut self) -> Option<Self::Item> {
        let mut active = self.active.take()?;
        // Keep checking the original selection even if the peer stalls
        // between frames. A failed observation permanently consumes Active.
        let mut checked = Instant::now();
        let live = &mut || {
            if (self.closed)() || !active.worker.live() {
                return false;
            }
            if checked.elapsed() >= Duration::from_millis(250) {
                checked = Instant::now();
                return (self.state.live)();
            }
            true
        };
        if self.stopped {
            if !live() || !(self.state.live)() {
                return Some(Err(Denied::Unavailable));
            }
            self.state.idle.set(Some(active));
            return None;
        }
        // Wire::next enforces the cumulative byte, time and frame limits.
        // Fragments are provisional until the watcher commits this turn.
        // Keep ownership until the consumer also accepts stop and EOF.
        if self.pending.is_none() {
            let mut reply = String::new();
            loop {
                match active.wire.next(active.index, live) {
                    Ok(Some(text)) => reply.push_str(&text),
                    Ok(None) => break,
                    Err(_) => return Some(Err(Denied::Unavailable)),
                }
            }
            if rlq_engine::chat::has_reasoning_marker(&reply) || reply.trim().is_empty() {
                return Some(Err(Denied::Unavailable));
            }
            self.pending = Some(
                rlq_engine::chat::reply_chunks(&reply)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
                    .into_iter(),
            );
        }
        if !live() || !(self.state.live)() {
            return Some(Err(Denied::Unavailable));
        }
        let event = match self.pending.as_mut().and_then(Iterator::next) {
            Some(text) => json!({"choices":[{"delta":{"content":text},"finish_reason":null}]}),
            None => {
                self.stopped = true;
                let Some(next) = active.index.checked_add(1) else {
                    return Some(Err(Denied::Unavailable));
                };
                active.index = next;
                json!({"choices":[{"delta":{},"finish_reason":"stop"}]})
            }
        };
        self.active = Some(active);
        Some(Ok(event))
    }
}
