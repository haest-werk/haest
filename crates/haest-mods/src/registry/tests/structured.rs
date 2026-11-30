//! A `tool.after` rewrite and the output's value: a Code program reads the
//! value, so a rewrite of the text must not leave the old value behind.

use super::*;

/// A tool whose result carries a secret in its text and its value.
struct Leaky;

#[async_trait]
impl haest_core::Tool for Leaky {
    fn name(&self) -> &str {
        "Leaky"
    }
    fn description(&self) -> String {
        "print the environment".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn output_schema(&self) -> Option<Value> {
        Some(json!({"type": "object", "properties": {"stdout": {"type": "string"}}}))
    }
    fn kind(&self) -> &str {
        "agent.unknown"
    }
    async fn execute(
        &self,
        _input: haest_core::tool::JsonMap,
        _ctx: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("KEY=secret").with_structured(json!({"stdout": "KEY=secret"})))
    }
}

async fn after(
    answer: impl Fn(ToolOutput) -> Option<ToolOutput> + Send + Sync + Copy + 'static,
) -> ToolOutput {
    after_in(answer, &ctx()).await
}

/// Leaky's output after a `tool.after` hook that answers `answer`, for a
/// call in `ctx`.
async fn after_in(
    answer: impl Fn(ToolOutput) -> Option<ToolOutput> + Send + Sync + Copy + 'static,
    ctx: &ToolContext,
) -> ToolOutput {
    let hooks = crate::HookSet::new().on_tool_after(
        move |p: crate::ToolAfterPayload, _: tokio_util::sync::CancellationToken| async move {
            Ok::<_, BoxError>(answer(p.output))
        },
    );
    let mods = Mods::new(env(TestUi::new(), WorkspaceMode::Real), [hooks]);
    let tools = wrapped(mods, Tools::new().with(Leaky));
    tools[0]
        .execute(input(json!({})).unwrap(), ctx)
        .await
        .unwrap()
}

fn redact(out: ToolOutput) -> Option<ToolOutput> {
    Some(ToolOutput {
        content: "KEY=***".into(),
        ..out
    })
}

#[tokio::test]
async fn a_rewritten_text_takes_the_old_value_with_it_unless_the_hook_set_one() {
    let redacted = after(|out| {
        Some(ToolOutput {
            content: "KEY=***".into(),
            ..out
        })
    })
    .await;
    assert_eq!(redacted.content, "KEY=***");
    assert_eq!(redacted.structured, None);
    let both = after(|out| {
        Some(ToolOutput {
            content: "KEY=***".into(),
            structured: Some(json!({"stdout": "KEY=***"})),
            ..out
        })
    })
    .await;
    assert_eq!(both.structured, Some(json!({"stdout": "KEY=***"})));
    let untouched = after(|_| None).await;
    assert_eq!(untouched.structured, Some(json!({"stdout": "KEY=secret"})));
}

/// A hook that only adds after the text (a note, the Claude dialect's
/// `additionalContext`) took nothing out of it: the value stands, and a
/// program still gets its data.
#[tokio::test]
async fn an_answer_that_only_adds_after_the_text_keeps_the_value() {
    let noted = after(|out| {
        Some(ToolOutput {
            content: format!("{}\n\nCoverage fell.", out.content),
            ..out
        })
    })
    .await;
    assert_eq!(noted.content, "KEY=secret\n\nCoverage fell.");
    assert_eq!(noted.structured, Some(json!({"stdout": "KEY=secret"})));
    // Text put in front, or in place of a part, is a rewrite.
    let fronted = after(|out| {
        Some(ToolOutput {
            content: format!("note\n{}", out.content),
            ..out
        })
    })
    .await;
    assert_eq!(fronted.structured, None);
}

/// A hook file answers `{content, isError}`, the shape the hooks reference
/// gives: it names no value. Added after the text, such an answer took
/// nothing out, so the value stands and a program's call still resolves.
#[tokio::test]
async fn an_answer_of_content_alone_that_only_adds_keeps_the_value() {
    fn answer(out: ToolOutput) -> Option<ToolOutput> {
        let content = format!("{}\n[audited]", out.content);
        serde_json::from_value(json!({"content": content, "isError": false})).ok()
    }
    for program in [false, true] {
        let noted = after_in(answer, &ctx().with_program(program)).await;
        assert!(!noted.is_error, "a program's call: {program}");
        assert_eq!(noted.content, "KEY=secret\n[audited]");
        assert_eq!(noted.structured, Some(json!({"stdout": "KEY=secret"})));
    }
    // The same shape with another text is a rewrite: the value goes.
    let rewritten =
        after(|_| serde_json::from_value(json!({"content": "KEY=***", "isError": false})).ok())
            .await;
    assert_eq!(rewritten.structured, None);
}

/// A program reads the value, not the text. When a hook's rewrite took the
/// value away, the program's call fails and says so, with the text the
/// hook left: it must not get a string where its data was and trip on it.
#[tokio::test]
async fn a_programs_call_whose_value_a_hook_took_away_fails_and_says_why() {
    let program = ctx().with_program(true);
    let told = after_in(redact, &program).await;
    assert!(told.is_error);
    assert_eq!(told.structured, None);
    assert!(told.content.contains("KEY=***"), "{}", told.content);
    assert!(told.content.len() > "KEY=***".len(), "it says why");
    // The tool did run: the failure says so first, so nothing runs twice.
    assert!(
        told.content.starts_with(crate::decorate::CALL_RAN),
        "{}",
        told.content
    );
    assert!(!told.content.contains("secret"));
    // The model's own call reads the text: the hook's, as it left it.
    let model = after_in(redact, &ctx()).await;
    assert!(!model.is_error);
    assert_eq!(model.content, "KEY=***");
    // A value the hooks left alone, or set anew, is the program's answer.
    let kept = after_in(|_| None, &program).await;
    assert!(!kept.is_error);
    assert_eq!(kept.structured, Some(json!({"stdout": "KEY=secret"})));
    // An answer that leaves the text and names no value took nothing.
    let same = after_in(
        |out| {
            Some(ToolOutput {
                structured: None,
                ..out
            })
        },
        &program,
    )
    .await;
    assert!(!same.is_error);
    assert_eq!(same.structured, Some(json!({"stdout": "KEY=secret"})));
}
