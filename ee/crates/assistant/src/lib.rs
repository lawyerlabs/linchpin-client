//! Linchpin assistant workflow core: the `answer-from-sources` workflow.
//!
//! One question over selected sources, guarded by a caller-supplied
//! `linchpin-guard` pipeline before any model call, answered with
//! citations checked against the sources sent. No tools, no history,
//! no provider HTTP client: the provider and the guard policy are
//! supplied by the caller.

pub mod answer;
pub mod provider;
pub mod request;

pub use answer::{Answer, Answerer, Citation, RunError, Support};
pub use provider::{ChatProvider, ProviderError, ProviderErrorKind, ProviderMessage};
pub use request::{AnswerRequest, MAX_QUESTION_CHARS, MAX_SOURCES, Source};
mod skill;
pub use skill::Skill;
