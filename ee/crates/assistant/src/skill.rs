//! Versioned instructions for an explicitly selected set of host-authorized passages.
//! A skill never searches for more data or applies a result.
use crate::{Answer, RunError, Source, Support};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skill {
    Answer,
    Summarize,
    Compare,
    Chronology,
    Review,
    Research,
    Draft,
    Explain,
    Redact,
}

impl Skill {
    pub const VERSION: u8 = 1;

    /// Slash commands are part of the original question and therefore part of retry identity.
    pub fn from_question(question: &str) -> Result<Self, RunError> {
        match question.split_whitespace().next() {
            Some("/summarize") => Ok(Self::Summarize),
            Some("/compare") => Ok(Self::Compare),
            Some("/chronology") => Ok(Self::Chronology),
            Some("/review") => Ok(Self::Review),
            Some("/research") => Ok(Self::Research),
            Some("/draft") => Ok(Self::Draft),
            Some("/explain") => Ok(Self::Explain),
            Some("/redact") => Ok(Self::Redact),
            Some(word) if !word.starts_with('/') => Ok(Self::Answer),
            _ => Err(RunError::InvalidRequest),
        }
    }

    /// Only the host can establish that the supplied sources are authorized research results.
    pub fn instruction(self, sources: &[Source], research_results: bool) -> Result<&'static str, RunError> {
        if sources.is_empty() || sources.iter().any(|source| source.text.trim().is_empty()) {
            return Err(RunError::InvalidRequest);
        }
        Ok(match self {
            Self::Answer => "Answer the question.",
            Self::Summarize => "Summarize the selected passages. State gaps and do not infer the contents of missing pages.",
            Self::Compare if sources.len() == 2 && sources[0].id != sources[1].id => {
                "Compare the two versions side by side. Cite both versions and identify unchanged wording and changes."
            }
            Self::Compare => return Err(RunError::InvalidRequest),
            Self::Chronology => "List dated events in order. Flag uncertain or missing dates. Do not calculate deadlines.",
            Self::Review => "List issues for human review, quoting the supporting language and identifying uncertainty.",
            Self::Research if research_results => "Prepare a research memo from the supplied results only. Distinguish authority and uncertainty.",
            Self::Research => return Err(RunError::GuardRefused),
            Self::Draft => "Propose a draft for review. Mark missing details with placeholders. Nothing has been sent or saved.",
            Self::Explain => "Explain in plain language. Preserve exceptions, conditions and material qualifications.",
            Self::Redact => "Suggest spans and reasons for human review. Do not claim anonymity, change the source or repeat sensitive values.",
        })
    }

    /// A valid source marker establishes provenance only. The reviewer checks the claim.
    pub fn review(self, text: String, sources: &[Source]) -> Result<Answer, RunError> {
        if text.trim().is_empty() || text.len() > 8192 {
            return Err(RunError::InvalidRequest);
        }
        let answer = crate::answer::check_citations(text, sources);
        if answer.support != Support::Supported || (self == Self::Compare && answer.citations.len() != 2) {
            return Err(RunError::InvalidRequest);
        }
        Ok(answer)
    }
}
