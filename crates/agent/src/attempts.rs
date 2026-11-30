//! Durable `"model.attempt"` ledger event emission and streaming attempt observer.
//!
//! Whenever a model call attempt fails, is retried inside a transport, or is
//! cancelled mid-flight after `model.request`, this module emits a `"model.attempt"`
//! ledger event carrying structured attempt metadata for usage accounting while
//! remaining excluded from prompt history reconstruction.

use crate::runner::Audit;
use crate::transport::{
    AttemptOutcome, CancelToken, StreamObserver, TransportAttempt, TransportError,
};
use serde_json::{json, Map, Value};
use std::time::Instant;

pub(crate) const MODEL_ATTEMPT_EVENT: &str = "model.attempt";

pub(crate) fn emit_model_attempt(
    audit: &mut Audit<'_>,
    turn: u32,
    provider: &str,
    model: &str,
    attempt: &TransportAttempt,
) -> Result<(), String> {
    let mut obj = Map::new();
    obj.insert("turn".into(), json!(turn));
    obj.insert("provider".into(), json!(provider));
    obj.insert("model".into(), json!(model));
    obj.insert("attempt".into(), json!(attempt.attempt.max(1)));
    obj.insert("outcome".into(), json!(attempt.outcome.as_str()));
    obj.insert("duration_ms".into(), json!(attempt.duration_ms));
    if let Some(kind) = attempt.error_kind {
        obj.insert("error_kind".into(), json!(kind.as_str()));
    }
    if let Some(status) = attempt.status {
        obj.insert("status".into(), json!(status));
    }
    if let Some(usage) = attempt.usage.as_ref().filter(|u| !u.is_null()) {
        obj.insert("usage".into(), usage.clone());
    }
    audit.emit(MODEL_ATTEMPT_EVENT, Value::Object(obj))?;
    Ok(())
}

pub(crate) fn record_terminal_attempt_failure(
    audit: &mut Audit<'_>,
    turn: u32,
    provider: &str,
    model: &str,
    attempt_num: u32,
    duration_ms: u64,
    err: &TransportError,
) -> Result<(), String> {
    let is_cancel = err.kind == crate::transport::TransportErrorKind::Cancelled;
    emit_model_attempt(
        audit,
        turn,
        provider,
        model,
        &TransportAttempt {
            attempt: attempt_num.max(1),
            outcome: if is_cancel {
                AttemptOutcome::Cancelled
            } else {
                AttemptOutcome::Failed
            },
            error_kind: (!is_cancel).then_some(err.kind),
            status: err.status,
            duration_ms,
            usage: None,
        },
    )
}

pub(crate) struct LoopAttemptObserver<'b, 'a> {
    pub(crate) audit: &'b mut Audit<'a>,
    pub(crate) cancel: Option<&'b CancelToken>,
    pub(crate) turn: u32,
    pub(crate) provider: &'b str,
    pub(crate) model: &'b str,
    pub(crate) recorded_retries: u32,
    pub(crate) attempt_start: Instant,
    pub(crate) emit_err: Option<String>,
}

impl<'b, 'a> LoopAttemptObserver<'b, 'a> {
    pub(crate) fn new(
        audit: &'b mut Audit<'a>,
        cancel: Option<&'b CancelToken>,
        turn: u32,
        provider: &'b str,
        model: &'b str,
    ) -> Self {
        Self {
            audit,
            cancel,
            turn,
            provider,
            model,
            recorded_retries: 0,
            attempt_start: Instant::now(),
            emit_err: None,
        }
    }

    pub(crate) fn next_attempt_num(&self) -> u32 {
        self.recorded_retries.saturating_add(1)
    }

    pub(crate) fn current_attempt_duration_ms(&self) -> u64 {
        self.attempt_start.elapsed().as_millis() as u64
    }

    pub(crate) fn take_emit_error(&mut self) -> Option<String> {
        self.emit_err.take()
    }
}

impl StreamObserver for LoopAttemptObserver<'_, '_> {
    fn on_text_delta(&mut self, delta: &str) {
        self.audit.sink.on_text_delta(delta);
    }

    fn on_thinking_delta(&mut self, delta: &str) {
        self.audit.sink.on_thinking_delta(delta);
    }

    fn on_attempt(&mut self, attempt: &TransportAttempt) {
        if self.emit_err.is_some() {
            return;
        }
        if attempt.outcome == AttemptOutcome::Retried {
            self.recorded_retries = self.recorded_retries.saturating_add(1);
        }
        let numbered = TransportAttempt {
            attempt: if attempt.attempt > 0 {
                attempt.attempt
            } else {
                self.recorded_retries.max(1)
            },
            ..attempt.clone()
        };
        if let Err(err) = emit_model_attempt(
            self.audit,
            self.turn,
            self.provider,
            self.model,
            &numbered,
        ) {
            self.emit_err = Some(err);
        }
        self.attempt_start = Instant::now();
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(CancelToken::is_cancelled)
    }
}
