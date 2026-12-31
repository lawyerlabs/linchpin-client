//! Behaviour tests for `answer-from-sources`: validation, guard
//! integration, citation checking, streaming, and error mapping.
//! All data is synthetic.

use std::cell::RefCell;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};

use linchpin_assistant::{AnswerRequest, Answerer, ChatProvider, ProviderError, ProviderErrorKind, ProviderMessage, RunError, Source, Support};
use linchpin_guard::{BlockCode, FailMode, GuardError, GuardRequest, Pipeline, Role, Stage, StageOutcome};

const MAX_BYTES: usize = 1024;

fn req(question: &str, sources: Vec<Source>) -> AnswerRequest {
    AnswerRequest::new(question, sources)
}

fn src(id: &str, text: &str) -> Source {
    Source::new(id, text)
}

fn pass_pipeline() -> Pipeline {
    Pipeline::builder().build()
}

fn collect_sink() -> (Arc<Mutex<Vec<String>>>, impl FnMut(&str) -> ControlFlow<()>) {
    let deltas = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::clone(&deltas);
    (deltas, move |d: &str| {
        shared.lock().unwrap().push(d.to_owned());
        ControlFlow::Continue(())
    })
}

fn answer_with(provider: Box<dyn ChatProvider>, pipeline: Pipeline, request: &AnswerRequest) -> Result<linchpin_assistant::Answer, RunError> {
    let answerer = Answerer::new(provider, pipeline, MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    answerer.answer("req-1", request, &mut sink)
}

// ---------- fake provider ----------

struct ScriptedProvider {
    replies: RefCell<Vec<Result<String, ProviderErrorKind>>>,
    calls: RefCell<usize>,
    seen: RefCell<Vec<Vec<ProviderMessage>>>,
}

impl ScriptedProvider {
    fn ok(replies: Vec<String>) -> Self {
        Self { replies: RefCell::new(replies.into_iter().map(Ok).collect()), calls: RefCell::new(0), seen: RefCell::new(Vec::new()) }
    }

    fn err(kind: ProviderErrorKind) -> Self {
        Self { replies: RefCell::new(vec![Err(kind)]), calls: RefCell::new(0), seen: RefCell::new(Vec::new()) }
    }
}

impl ChatProvider for ScriptedProvider {
    fn complete(&self, messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
        *self.calls.borrow_mut() += 1;
        self.seen.borrow_mut().push(messages.to_vec());
        let reply = self.replies.borrow_mut().pop().unwrap_or_else(|| Ok(String::new()));
        let text = reply.map_err(ProviderError::new)?;
        for word in text.split_inclusive(' ') {
            if !word.is_empty() && sink(word).is_break() {
                return Err(ProviderError::new(ProviderErrorKind::Cancelled));
            }
        }
        Ok(text)
    }
}

/// Provider whose call count stays observable after the answerer drops it.
struct CountingProvider {
    calls: Arc<Mutex<usize>>,
}

impl CountingProvider {
    fn new() -> (Self, Arc<Mutex<usize>>) {
        let calls = Arc::new(Mutex::new(0usize));
        (Self { calls: Arc::clone(&calls) }, calls)
    }
}

impl ChatProvider for CountingProvider {
    fn complete(&self, _messages: &[ProviderMessage], _sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
        *self.calls.lock().unwrap() += 1;
        Ok(String::new())
    }
}

fn assert_zero_calls(calls: &Arc<Mutex<usize>>) {
    assert_eq!(*calls.lock().unwrap(), 0, "provider must not be called");
}

// ---------- guard stages ----------

struct BlockingStage;

impl Stage for BlockingStage {
    fn name(&self) -> &'static str {
        "blocking"
    }
    fn run(&self, _request: GuardRequest) -> Result<StageOutcome, GuardError> {
        Ok(StageOutcome::Block(BlockCode::STAGE_REFUSED))
    }
}

struct ErrorStage;

impl Stage for ErrorStage {
    fn name(&self) -> &'static str {
        "erroring"
    }
    fn run(&self, _request: GuardRequest) -> Result<StageOutcome, GuardError> {
        Err(GuardError("boom".to_owned()))
    }
}

struct RewriteStage;

impl Stage for RewriteStage {
    fn name(&self) -> &'static str {
        "rewrite"
    }
    fn run(&self, mut request: GuardRequest) -> Result<StageOutcome, GuardError> {
        for message in &mut request.messages {
            message.text = message.text.replace("secret-word", "[redacted]");
        }
        Ok(StageOutcome::Continue(request))
    }
}

struct DropLastStage;

impl Stage for DropLastStage {
    fn name(&self) -> &'static str {
        "dropping"
    }
    fn run(&self, mut request: GuardRequest) -> Result<StageOutcome, GuardError> {
        request.messages.pop();
        Ok(StageOutcome::Continue(request))
    }
}

struct SwapFirstTwoStage;

impl Stage for SwapFirstTwoStage {
    fn name(&self) -> &'static str {
        "swapping"
    }
    fn run(&self, mut request: GuardRequest) -> Result<StageOutcome, GuardError> {
        if request.messages.len() >= 2 {
            request.messages.swap(0, 1);
        }
        Ok(StageOutcome::Continue(request))
    }
}

struct SwapSourceTextsStage;

impl Stage for SwapSourceTextsStage {
    fn name(&self) -> &'static str {
        "swap-sources"
    }
    fn run(&self, mut request: GuardRequest) -> Result<StageOutcome, GuardError> {
        let tool_indexes: Vec<usize> = request.messages.iter().enumerate().filter(|(_, m)| m.role == Role::Tool).map(|(i, _)| i).collect();
        if let [first, second, ..] = tool_indexes[..] {
            request.messages.swap(first, second);
        }
        Ok(StageOutcome::Continue(request))
    }
}

struct RoleRecordingStage {
    seen: Arc<Mutex<Vec<Role>>>,
}

impl Stage for RoleRecordingStage {
    fn name(&self) -> &'static str {
        "recording"
    }
    fn run(&self, request: GuardRequest) -> Result<StageOutcome, GuardError> {
        self.seen.lock().map(|mut guard| guard.extend(request.messages.iter().map(|m| m.role))).ok();
        Ok(StageOutcome::Continue(request))
    }
}

// ---------- validation ----------

#[test]
fn invalid_requests_make_zero_provider_calls() {
    let cases: Vec<(AnswerRequest, &'static str)> = vec![
        (req("   ", vec![src("a", "text")]), "invalid_request"),
        (req(&"x".repeat(linchpin_assistant::MAX_QUESTION_CHARS + 1), vec![src("a", "text")]), "invalid_request"),
        (req("hi", vec![]), "invalid_request"),
        (req("hi", (0..linchpin_assistant::MAX_SOURCES + 1).map(|i| src(&format!("s{i}"), "t")).collect()), "invalid_request"),
        (req("hi", vec![src("", "text")]), "invalid_request"),
        (req("hi", vec![src("a", "one"), src("a", "two")]), "invalid_request"),
    ];
    for (request, reason) in cases {
        let provider = ScriptedProvider::ok(vec!["never".to_owned()]);
        let answerer = Answerer::new(Box::new(provider), pass_pipeline(), MAX_BYTES);
        let (_deltas, mut sink) = collect_sink();
        let err = answerer.answer("req-1", &request, &mut sink).unwrap_err();
        assert_eq!(err.reason(), reason);
    }
    // Oversized source set: within field limits, over the byte budget.
    let request = req("hi", vec![src("a", &"x".repeat(MAX_BYTES + 1))]);
    let (provider, calls) = CountingProvider::new();
    let answerer = Answerer::new(Box::new(provider), pass_pipeline(), MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    let err = answerer.answer("req-1", &request, &mut sink).unwrap_err();
    assert_eq!(err.reason(), "too_large");
    assert_zero_calls(&calls);
}

#[test]
fn invalid_requests_never_reach_the_provider() {
    // The scripted provider is wrapped so call count is observable after
    // the answerer drops it: use a shared counter via a second provider.
    struct SharedProvider {
        calls: Arc<Mutex<usize>>,
    }
    impl ChatProvider for SharedProvider {
        fn complete(&self, _messages: &[ProviderMessage], _sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            *self.calls.lock().unwrap() += 1;
            Ok(String::new())
        }
    }
    let calls = Arc::new(Mutex::new(0usize));
    let answerer = Answerer::new(Box::new(SharedProvider { calls: Arc::clone(&calls) }), pass_pipeline(), MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    let _ = answerer.answer("req-1", &req("", vec![src("a", "text")]), &mut sink).unwrap_err();
    assert_eq!(*calls.lock().unwrap(), 0);
}

// ---------- guard ----------

#[test]
fn blocking_stage_makes_zero_calls() {
    let (provider, calls) = CountingProvider::new();
    let pipeline = Pipeline::builder().stage(BlockingStage).build();
    let answerer = Answerer::new(Box::new(provider), pipeline, MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    let err = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap_err();
    assert_eq!(err.reason(), "guard_refused");
    assert_zero_calls(&calls);
}

#[test]
fn fail_open_pipeline_refuses_before_provider() {
    let (provider, calls) = CountingProvider::new();
    let pipeline = Pipeline::builder().fail_mode(FailMode::FailOpen).stage(ErrorStage).build();
    let answerer = Answerer::new(Box::new(provider), pipeline, MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    let err = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap_err();
    assert_eq!(err.reason(), "guard_refused");
    assert_zero_calls(&calls);
}

#[test]
fn erroring_stage_fails_closed() {
    let (provider, calls) = CountingProvider::new();
    let pipeline = Pipeline::builder().stage(ErrorStage).build();
    let answerer = Answerer::new(Box::new(provider), pipeline, MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    let err = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap_err();
    assert_eq!(err.reason(), "guard_refused");
    assert_zero_calls(&calls);
}

#[test]
fn pipeline_max_len_block_is_too_large() {
    let (provider, calls) = CountingProvider::new();
    let pipeline = Pipeline::builder().max_len(1).build();
    let answerer = Answerer::new(Box::new(provider), pipeline, MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    let err = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap_err();
    assert_eq!(err.reason(), "too_large");
    assert_zero_calls(&calls);
}

#[test]
fn stage_swapping_source_texts_fails_closed() {
    let (provider, calls) = CountingProvider::new();
    let pipeline = Pipeline::builder().stage(SwapSourceTextsStage).build();
    let answerer = Answerer::new(Box::new(provider), pipeline, MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    let err = answerer.answer("req-1", &req("hi", vec![src("a", "first"), src("b", "second")]), &mut sink).unwrap_err();
    assert_eq!(err.reason(), "guard_refused");
    assert_zero_calls(&calls);
}

#[test]
fn guard_sees_sources_as_tool_and_question_as_user() {
    let seen_roles = Arc::new(Mutex::new(Vec::new()));
    let pipeline = Pipeline::builder().stage(RoleRecordingStage { seen: Arc::clone(&seen_roles) }).build();
    let answer = answer_with(
        Box::new(ScriptedProvider::ok(vec!["Answer [1].".to_owned()])),
        pipeline,
        &req("question?", vec![src("a", "first"), src("b", "second")]),
    )
    .unwrap();
    assert_eq!(answer.support, Support::Supported);
    assert_eq!(*seen_roles.lock().unwrap(), vec![Role::System, Role::Tool, Role::Tool, Role::User]);
}

#[test]
fn rewriting_stage_text_is_what_provider_receives() {
    struct SharedProvider {
        seen: Arc<Mutex<Vec<Vec<ProviderMessage>>>>,
    }
    impl ChatProvider for SharedProvider {
        fn complete(&self, messages: &[ProviderMessage], _sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            self.seen.lock().unwrap().push(messages.to_vec());
            Ok("Answer [1].".to_owned())
        }
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let pipeline = Pipeline::builder().stage(RewriteStage).build();
    let answerer = Answerer::new(Box::new(SharedProvider { seen: Arc::clone(&seen) }), pipeline, MAX_BYTES);
    let (_deltas, mut sink) = collect_sink();
    answerer.answer("req-1", &req("the secret-word here", vec![src("a", "text")]), &mut sink).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(matches!(&seen[0][1], ProviderMessage::Source { text, .. } if text == "text"));
    assert!(matches!(&seen[0][2], ProviderMessage::User(text) if text.contains("[redacted]") && !text.contains("secret-word")));
}

#[test]
fn stage_that_drops_or_reorders_messages_fails_closed() {
    for pipeline in [Pipeline::builder().stage(DropLastStage).build(), Pipeline::builder().stage(SwapFirstTwoStage).build()] {
        let answerer = Answerer::new(Box::new(ScriptedProvider::ok(vec!["never".to_owned()])), pipeline, MAX_BYTES);
        let (_deltas, mut sink) = collect_sink();
        let err = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap_err();
        assert_eq!(err.reason(), "guard_refused");
    }
}

// ---------- citations ----------

#[test]
fn valid_markers_are_supported_and_mapped_to_ids() {
    let answer = answer_with(
        Box::new(ScriptedProvider::ok(vec!["The lease ends in March [1]. Rent is due monthly [2], and [1] says so too.".to_owned()])),
        pass_pipeline(),
        &req("when?", vec![src("lease", "ends"), src("rent", "monthly")]),
    )
    .unwrap();
    assert_eq!(answer.support, Support::Supported);
    assert_eq!(answer.removed_citations, 0);
    assert_eq!(
        answer.citations,
        vec![
            linchpin_assistant::Citation { marker: 1, source_id: "lease".to_owned() },
            linchpin_assistant::Citation { marker: 2, source_id: "rent".to_owned() },
        ]
    );
    assert!(answer.text.contains("[1]") && answer.text.contains("[2]"));
}

#[test]
fn invented_marker_is_stripped_and_partial() {
    let answer = answer_with(
        Box::new(ScriptedProvider::ok(vec!["It ends in March [1] and the sky is blue [7].".to_owned()])),
        pass_pipeline(),
        &req("when?", vec![src("lease", "ends"), src("rent", "monthly")]),
    )
    .unwrap();
    assert_eq!(answer.support, Support::Partial);
    assert_eq!(answer.removed_citations, 1);
    assert!(!answer.text.contains("[7]"));
    assert!(answer.text.contains("[1]"));
}

#[test]
fn malformed_out_of_range_markers_are_stripped_and_counted() {
    let answer = answer_with(
        Box::new(ScriptedProvider::ok(vec!["It ends in March [1] and the sky is blue [7 ] or [ 9].".to_owned()])),
        pass_pipeline(),
        &req("when?", vec![src("lease", "ends"), src("rent", "monthly")]),
    )
    .unwrap();
    assert_eq!(answer.support, Support::Partial);
    assert_eq!(answer.removed_citations, 2);
    assert!(!answer.text.contains("[7"));
    assert!(!answer.text.contains("[ 9"));
    assert!(answer.text.contains("[1]"));
}

#[test]
fn malformed_in_range_markers_are_normalized_and_counted_valid() {
    let answer = answer_with(
        Box::new(ScriptedProvider::ok(vec!["It ends in March [ 1 ] and rent [2 ].".to_owned()])),
        pass_pipeline(),
        &req("when?", vec![src("lease", "ends"), src("rent", "monthly")]),
    )
    .unwrap();
    assert_eq!(answer.support, Support::Supported);
    assert_eq!(answer.removed_citations, 0);
    assert_eq!(
        answer.citations,
        vec![
            linchpin_assistant::Citation { marker: 1, source_id: "lease".to_owned() },
            linchpin_assistant::Citation { marker: 2, source_id: "rent".to_owned() },
        ]
    );
    assert!(answer.text.contains("[1]") && answer.text.contains("[2]"));
    assert!(!answer.text.contains("[ 1") && !answer.text.contains("[2 ]"));
}

#[test]
fn no_valid_marker_is_unsupported() {
    let answer = answer_with(
        Box::new(ScriptedProvider::ok(vec!["The sources do not answer this.".to_owned()])),
        pass_pipeline(),
        &req("when?", vec![src("lease", "ends")]),
    )
    .unwrap();
    assert_eq!(answer.support, Support::Unsupported);
    assert!(answer.citations.is_empty());
}

// ---------- streaming and errors ----------

#[test]
fn deltas_reach_sink_and_final_text_is_authoritative() {
    struct LyingStreamer;
    impl ChatProvider for LyingStreamer {
        fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            let _ = sink("Hel");
            let _ = sink("lo");
            Ok("Hello, final text [1].".to_owned())
        }
    }
    let answerer = Answerer::new(Box::new(LyingStreamer), pass_pipeline(), MAX_BYTES);
    let (deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap();
    // Sanitized deltas stream; final text is authoritative, so only the
    // missing suffix (not the whole final text) is emitted afterwards.
    assert_eq!(*deltas.lock().unwrap(), vec!["Hel", "lo", ", final text [1]."]);
    assert_eq!(answer.text, "Hello, final text [1].");
}

#[test]
fn sink_never_receives_invented_citation_markers() {
    // Provider streams the invented marker in a delta and returns it in
    // the final text; the sink must see neither, only the cleaned text.
    struct InventingStreamer;
    impl ChatProvider for InventingStreamer {
        fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            let _ = sink("It ends in March [1] and the sky is blue [7].");
            Ok("It ends in March [1] and the sky is blue [7].".to_owned())
        }
    }
    let answerer = Answerer::new(Box::new(InventingStreamer), pass_pipeline(), MAX_BYTES);
    let (deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("when?", vec![src("lease", "ends")]), &mut sink).unwrap();
    assert_eq!(answer.removed_citations, 1);
    assert!(!answer.text.contains("[7]"));
    let streamed: String = deltas.lock().unwrap().concat();
    assert_eq!(streamed, answer.text);
    assert!(!streamed.contains("[7]"));
}

#[test]
fn split_invented_marker_never_reaches_sink() {
    struct SplitStreamer;
    impl ChatProvider for SplitStreamer {
        fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            let _ = sink("Blue [");
            let _ = sink("7");
            let _ = sink("] and red [1].");
            Ok("Blue [7] and red [1].".to_owned())
        }
    }
    let answerer = Answerer::new(Box::new(SplitStreamer), pass_pipeline(), MAX_BYTES);
    let (deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("color?", vec![src("a", "text")]), &mut sink).unwrap();
    assert_eq!(answer.text, "Blue  and red [1].");
    assert_eq!(*deltas.lock().unwrap(), vec!["Blue ", " and red [1]."]);
    assert!(!deltas.lock().unwrap().concat().contains("[7]"));
}

#[test]
fn nested_invented_marker_inside_non_numeric_span_never_reaches_sink() {
    struct NestedStreamer;
    impl ChatProvider for NestedStreamer {
        fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            let _ = sink("x[abc[7]y [1].");
            Ok("x[abc[7]y [1].".to_owned())
        }
    }
    let answerer = Answerer::new(Box::new(NestedStreamer), pass_pipeline(), MAX_BYTES);
    let (deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("q?", vec![src("a", "text")]), &mut sink).unwrap();
    assert_eq!(answer.text, "x[abcy [1].");
    assert_eq!(answer.removed_citations, 1);
    assert_eq!(deltas.lock().unwrap().concat(), answer.text);
}

#[test]
fn split_nested_invented_marker_never_reaches_sink() {
    struct SplitNestedStreamer;
    impl ChatProvider for SplitNestedStreamer {
        fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            let _ = sink("x[abc[7");
            let _ = sink("]y [1].");
            Ok("x[abc[7]y [1].".to_owned())
        }
    }
    let answerer = Answerer::new(Box::new(SplitNestedStreamer), pass_pipeline(), MAX_BYTES);
    let (deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("q?", vec![src("a", "text")]), &mut sink).unwrap();
    assert_eq!(answer.text, "x[abcy [1].");
    assert_eq!(answer.removed_citations, 1);
    assert_eq!(deltas.lock().unwrap().concat(), answer.text);
    assert!(!deltas.lock().unwrap().concat().contains("[7"));
}

#[test]
fn nested_valid_marker_inside_non_numeric_span_is_kept_normalized() {
    struct NestedValidStreamer;
    impl ChatProvider for NestedValidStreamer {
        fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            let _ = sink("x[abc[ 1 ]y.");
            Ok("x[abc[ 1 ]y.".to_owned())
        }
    }
    let answerer = Answerer::new(Box::new(NestedValidStreamer), pass_pipeline(), MAX_BYTES);
    let (deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("q?", vec![src("a", "text")]), &mut sink).unwrap();
    assert_eq!(answer.text, "x[abc[1]y.");
    assert_eq!(deltas.lock().unwrap().concat(), answer.text);
}

struct DeltasProvider {
    deltas: &'static [&'static str],
    final_text: &'static str,
}

impl ChatProvider for DeltasProvider {
    fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
        for delta in self.deltas {
            if sink(delta).is_break() {
                return Err(ProviderError::new(ProviderErrorKind::Cancelled));
            }
        }
        Ok(self.final_text.to_owned())
    }
}

fn streamed_text(deltas: &Arc<Mutex<Vec<String>>>) -> String {
    deltas.lock().unwrap().concat()
}

#[test]
fn flush_passes_unterminated_numeric_and_whitespace_partials_unchanged() {
    for (deltas, final_text) in
        [(&["Answer [7"][..], "Answer [7"), (&["Answer [ 1"][..], "Answer [ 1"), (&["Answer [ "][..], "Answer [ "), (&["Answer ["][..], "Answer [")]
    {
        let answerer = Answerer::new(Box::new(DeltasProvider { deltas, final_text }), pass_pipeline(), MAX_BYTES);
        let (sink_deltas, mut sink) = collect_sink();
        let answer = answerer.answer("req-1", &req("q?", vec![src("a", "text")]), &mut sink).unwrap();
        assert_eq!(answer.text, final_text);
        assert_eq!(streamed_text(&sink_deltas), final_text);
    }
}

#[test]
fn closed_overflow_marker_is_stripped_like_check_citations() {
    // Parse-overflow and out-of-range closed markers both strip.
    let answerer = Answerer::new(
        Box::new(DeltasProvider {
            deltas: &["x [99999999999999999999999999] y [99] z [1]."],
            final_text: "x [99999999999999999999999999] y [99] z [1].",
        }),
        pass_pipeline(),
        MAX_BYTES,
    );
    let (sink_deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("q?", vec![src("a", "text")]), &mut sink).unwrap();
    assert_eq!(answer.text, "x  y  z [1].");
    assert_eq!(answer.removed_citations, 2);
    assert_eq!(streamed_text(&sink_deltas), answer.text);
}

#[test]
fn split_whitespace_invalid_marker_is_stripped_like_check_citations() {
    let answerer = Answerer::new(
        Box::new(DeltasProvider { deltas: &["Blue [ ", "7", "] and red [1]."], final_text: "Blue [ 7] and red [1]." }),
        pass_pipeline(),
        MAX_BYTES,
    );
    let (sink_deltas, mut sink) = collect_sink();
    let answer = answerer.answer("req-1", &req("q?", vec![src("a", "text")]), &mut sink).unwrap();
    assert_eq!(answer.text, "Blue  and red [1].");
    assert_eq!(answer.removed_citations, 1);
    assert_eq!(streamed_text(&sink_deltas), answer.text);
}

#[test]
fn sink_break_cancels_with_no_answer() {
    let answerer = Answerer::new(Box::new(ScriptedProvider::ok(vec!["some answer [1]".to_owned()])), pass_pipeline(), MAX_BYTES);
    let mut sink = |_d: &str| ControlFlow::Break(());
    let err = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap_err();
    assert_eq!(err.reason(), "cancelled");
}

#[test]
fn sink_break_stops_provider_streaming_promptly() {
    // Provider counts every callback invocation and respects `Break`
    // by returning `Cancelled`; a breaking caller sink must stop it
    // after the first delta, with no raw delta delivered.
    struct CountingStreamer {
        callbacks: Arc<Mutex<usize>>,
    }
    impl ChatProvider for CountingStreamer {
        fn complete(&self, _messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError> {
            for _ in 0..5 {
                *self.callbacks.lock().unwrap() += 1;
                if sink("raw delta [7]").is_break() {
                    return Err(ProviderError::new(ProviderErrorKind::Cancelled));
                }
            }
            Ok("unreachable".to_owned())
        }
    }
    let callbacks = Arc::new(Mutex::new(0usize));
    let answerer = Answerer::new(Box::new(CountingStreamer { callbacks: Arc::clone(&callbacks) }), pass_pipeline(), MAX_BYTES);
    let mut sink = |d: &str| {
        assert!(!d.contains("[7]"), "caller sink must never receive an invalid marker");
        ControlFlow::Break(())
    };
    let err = answerer.answer("req-1", &req("hi", vec![src("a", "text")]), &mut sink).unwrap_err();
    assert_eq!(err, RunError::Cancelled);
    assert_eq!(*callbacks.lock().unwrap(), 1, "provider must stop after the first sink Break");
}

#[test]
fn provider_error_kinds_map_to_reasons_without_leaking_content() {
    let cases = [
        (ProviderErrorKind::Unavailable, "model_unavailable"),
        (ProviderErrorKind::Timeout, "timeout"),
        (ProviderErrorKind::Cancelled, "cancelled"),
        (ProviderErrorKind::BadResponse, "internal"),
        (ProviderErrorKind::TooLarge, "internal"),
    ];
    for (kind, reason) in cases {
        let answerer = Answerer::new(Box::new(ScriptedProvider::err(kind)), pass_pipeline(), MAX_BYTES);
        let (_deltas, mut sink) = collect_sink();
        let err = answerer.answer("req-1", &req("SECRET-QUESTION", vec![src("a", "SECRET-SOURCE")]), &mut sink).unwrap_err();
        assert_eq!(err.reason(), reason, "kind {kind:?}");
        assert!(!err.to_string().contains("SECRET-QUESTION"));
        assert!(!err.to_string().contains("SECRET-SOURCE"));
    }
}

#[test]
fn skills_reject_unavailable_evidence_and_invented_references() {
    use linchpin_assistant::Skill;
    let one = src("manual-v1", "Wait for ten minutes.");
    let two = src("manual-v2", "Wait for twenty minutes.");
    let versions = [one.clone(), two];
    let compare = Skill::from_question(" /compare cooling times").unwrap();
    assert!(compare.instruction(&versions, false).is_ok());
    assert!(compare.instruction(&versions[..1], false).is_err());
    assert!(compare.instruction(&[one.clone(), one], false).is_err());
    for reply in ["Only one [1]", "Repeated [1] [1]", "Invented [1] [2] [3]"] {
        assert!(compare.review(reply.into(), &versions).is_err());
    }
    let answer = compare.review("Ten [1] versus twenty [2]".into(), &versions).unwrap();
    assert_eq!(answer.citations[1].source_id, "manual-v2");
    assert!(Skill::from_question("/send").is_err());
    assert!(Skill::from_question("/research").unwrap().instruction(&versions, false).is_err());
    assert!(Skill::Research.instruction(&versions, true).is_ok());
    for command in ["/summarize", "/chronology", "/review", "/draft", "/explain", "/redact"] {
        let skill = Skill::from_question(command).unwrap();
        assert!(skill.instruction(&versions, false).is_ok());
        assert!(skill.instruction(&[], false).is_err());
        assert!(skill.review("Uncited".into(), &versions).is_err());
    }
}
