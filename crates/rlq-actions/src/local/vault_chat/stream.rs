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
    stopped: bool,
}
impl Iterator for Events<'_> {
    type Item = std::result::Result<Value, Denied>;
    fn next(&mut self) -> Option<Self::Item> {
        let mut active = self.active.take()?;
        let live = &mut || !(self.closed)() && active.worker.live();
        if self.stopped {
            if !live() || !(self.state.live)() {
                return Some(Err(Denied::Unavailable));
            }
            self.state.idle.set(Some(active));
            return None;
        }
        let event = match active.wire.next(active.index, live) {
            Ok(Some(text)) => json!({"choices":[{"delta":{"content":text},"finish_reason":null}]}),
            Ok(None) if (self.state.live)() => {
                self.stopped = true;
                active.index = active.index.checked_add(1)?;
                json!({"choices":[{"delta":{},"finish_reason":"stop"}]})
            }
            _ => return Some(Err(Denied::Unavailable)),
        };
        self.active = Some(active);
        Some(Ok(event))
    }
}
