//! A wrapped tool is the wrapped one in every part the wrapper leaves alone.

use super::*;
use crate::workspace::ShutWorkspace;

/// A tool whose every part differs from `Tool`'s defaults.
struct Pay;

#[async_trait]
impl Tool for Pay {
    fn name(&self) -> &str {
        "Pay"
    }
    fn description(&self) -> String {
        "Send a payment.".into()
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use Pay only when the user asked for a payment.".into())
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"to": {"type": "string"}}})
    }
    fn output_schema(&self) -> Option<Value> {
        Some(json!({"type": "object", "properties": {"id": {"type": "string"}}}))
    }
    fn program_description(&self) -> String {
        "Send a payment; a program's call returns its id.".into()
    }
    fn program_parameters(&self) -> Value {
        json!({"type": "object", "properties": {"to": {"type": "string"}, "batch": {"type": "number"}}})
    }
    fn kind(&self) -> &str {
        "payment.send"
    }
    fn read_only(&self) -> bool {
        true
    }
    fn on_resume(&self) -> OnResume {
        OnResume::Lookup
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        let mut out = input.clone();
        out.insert("canonical".into(), json!(true));
        out
    }
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let by = if ctx.is_program() {
            "a program"
        } else {
            "the model"
        };
        Ok(ToolOutput::text(format!("paid, for {by}")).with_structured(json!({"id": "p1"})))
    }
}

/// A wrapper that says nothing of its own.
struct Bare(ToolRef);

impl ToolWrapper for Bare {
    fn inner(&self) -> &ToolRef {
        &self.0
    }
}

/// Every part of a tool, as the loop and a host read it.
#[derive(Debug, Clone, PartialEq)]
struct Parts {
    name: String,
    description: String,
    prompt_guide: Option<String>,
    parameters: Value,
    output_schema: Option<Value>,
    program_description: String,
    program_parameters: Value,
    kind: String,
    read_only: bool,
    on_resume: OnResume,
    canonical: JsonMap,
    output: String,
    /// What a program's call is answered.
    program_output: String,
    structured: Option<Value>,
}

async fn parts(tool: &ToolRef) -> Parts {
    let input = map(json!({"to": "a"}));
    let ctx = ToolContext::new("/", ShutWorkspace);
    let out = tool.execute(input.clone(), &ctx).await.unwrap();
    let program = ctx.clone().with_program(true);
    let program_out = tool.execute(input.clone(), &program).await.unwrap();
    Parts {
        name: tool.name().into(),
        description: tool.description(),
        prompt_guide: tool.prompt_guide(),
        parameters: tool.parameters(),
        output_schema: tool.output_schema(),
        program_description: tool.program_description(),
        program_parameters: tool.program_parameters(),
        kind: tool.kind().into(),
        read_only: tool.read_only(),
        on_resume: tool.on_resume(),
        canonical: tool.canonical_input(&input),
        output: out.content,
        program_output: program_out.content,
        structured: out.structured,
    }
}

#[tokio::test]
async fn a_wrapper_that_changes_nothing_is_the_wrapped_tool_in_every_part() {
    let pay = ToolRef::new(Pay);
    let wrapped = ToolRef::new(Bare(pay.clone()));
    assert_eq!(parts(&wrapped).await, parts(&pay).await);
}

#[tokio::test]
async fn an_override_changes_what_the_model_reads_and_nothing_else() {
    let schema = json!({"type": "object", "properties": {"payee": {"type": "string"}}});
    let changed = ToolRef::new(
        ToolOverride::new(Pay)
            .with_name("Transfer")
            .with_description("Move money.")
            .with_parameters(schema.clone()),
    );
    let want = Parts {
        name: "Transfer".into(),
        description: "Move money.".into(),
        // The host's description is what a program reads too.
        program_description: "Move money.".into(),
        // Pay's line names Pay: a renamed tool has none until it is given one.
        prompt_guide: None,
        // The host's schema is what a program reads too.
        program_parameters: schema.clone(),
        parameters: schema,
        ..parts(&ToolRef::new(Pay)).await
    };
    assert_eq!(parts(&changed).await, want);
    let guided = ToolRef::new(
        ToolOverride::new(Pay)
            .with_name("Transfer")
            .with_prompt_guide("Use Transfer for payments."),
    );
    assert_eq!(
        guided.prompt_guide().as_deref(),
        Some("Use Transfer for payments.")
    );
    let quiet = ToolRef::new(ToolOverride::new(Pay).without_prompt_guide());
    assert_eq!(quiet.prompt_guide(), None);
}

#[tokio::test]
async fn an_override_of_one_part_keeps_the_others() {
    let described = ToolRef::new(ToolOverride::new(Pay).with_description("Move money."));
    let want = Parts {
        description: "Move money.".into(),
        program_description: "Move money.".into(),
        ..parts(&ToolRef::new(Pay)).await
    };
    assert_eq!(parts(&described).await, want);
}

/// What a program reads about a tool is the tool's own word for it, unless
/// the host described the tool itself.
#[tokio::test]
async fn an_override_that_sets_no_description_keeps_what_a_program_reads() {
    let pay = ToolRef::new(Pay);
    assert_ne!(pay.program_description(), pay.description());
    let renamed = ToolRef::new(ToolOverride::new(Pay).with_name("Transfer"));
    assert_eq!(renamed.program_description(), pay.program_description());
    assert_eq!(renamed.description(), pay.description());
    assert_ne!(pay.program_parameters(), pay.parameters());
    assert_eq!(renamed.program_parameters(), pay.program_parameters());
    assert_eq!(renamed.parameters(), pay.parameters());
}

/// A tool with no word of its own for a program is described to it as to
/// the model, its input too.
#[test]
fn a_program_reads_what_the_model_does_unless_the_tool_says_otherwise() {
    struct Plain;
    #[async_trait]
    impl Tool for Plain {
        fn name(&self) -> &str {
            "Plain"
        }
        fn description(&self) -> String {
            "Does a thing.".into()
        }
        fn parameters(&self) -> Value {
            json!({"type": "object"})
        }
        fn kind(&self) -> &str {
            "agent.unknown"
        }
        async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
            Ok(ToolOutput::text(""))
        }
    }
    assert_eq!(Plain.program_description(), Plain.description());
    assert_eq!(Plain.program_parameters(), Plain.parameters());
}

/// A context is the model's own call until it is made a program's, and a
/// clone of it stays what it was.
#[test]
fn a_context_is_a_programs_only_when_made_one() {
    let model = ToolContext::new("/", ShutWorkspace);
    assert!(!model.is_program());
    let program = model.clone().with_program(true);
    assert!(program.is_program());
    assert!(program.clone().is_program());
    assert!(!model.is_program());
    assert!(!program.with_program(false).is_program());
}
