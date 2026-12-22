use serde_json::json;

use super::*;

const NAMES: [&str; 2] = ["event", "steps"];

fn data() -> Map<String, Value> {
    let Value::Object(data) = json!({
        "event": {
            "path": "src/a.rs",
            "lines": ["ok", "ERROR x"],
            "runs": [{ "name": "ci", "steps": ["a", "b"] }],
            "many": (0..1_000).collect::<Vec<_>>(),
            "s": "xxxxxxxxxxxxxxxx",
        },
        "steps": { "test": { "outcome": "failure", "outputs": { "json": { "ours": true } } } },
    }) else {
        unreachable!()
    };
    data
}

fn holds_in(text: &str, status: JobStatus) -> Result<bool, ConditionError> {
    let clock = Clock::new();
    Condition::compile(text, &NAMES)?.holds(&Data::new(&clock, &data(), status))
}

fn holds(text: &str) -> Result<bool, ConditionError> {
    holds_in(text, JobStatus::Success)
}

#[test]
fn what_a_rule_asks_is_answered() {
    for text in [
        "steps.test.outcome == 'failure' && steps.test.outputs.json.ours",
        "event.lines.exists(l, l.contains('ERROR'))",
        "event.runs.exists(r, r.name == 'ci' && r.steps.all(s, s != ''))",
        "event.lines.filter(l, l.startsWith('ERR')).size() == 1",
        "event.path in ['src/a.rs', 'b']",
        "['.rs', '.toml'].exists(end, event.path.endsWith(end))",
        "event.path.matches('^src/.*[.]rs$')",
        "!has(event.missing)",
        // Whole numbers of JSON count with those written here.
        "size(event.lines) + event.runs.size() == 3",
        "event.many[3] * 2 + 1 == 7 && event.many[3] - 5 == -2",
    ] {
        assert_eq!(holds(text), Ok(true), "{text}");
    }
}

#[test]
fn a_jobs_status_functions_answer_as_githubs_do() {
    use JobStatus::{Cancelled, Failure, Success};
    for (text, status, holds) in [
        ("success()", Success, true),
        ("success()", Failure, false),
        ("failure()", Failure, true),
        (
            "failure() && steps.test.outcome == 'failure'",
            Failure,
            true,
        ),
        ("cancelled()", Cancelled, true),
        ("always()", Cancelled, true),
        ("!cancelled()", Failure, true),
    ] {
        assert_eq!(holds_in(text, status), Ok(holds), "{text} at {status:?}");
    }
}

/// A typo is an error when the rule is read, never a condition that is
/// false forever.
#[test]
fn an_unknown_name_or_function_is_found_before_it_runs() {
    let compile = |text| Condition::compile(text, &NAMES).unwrap_err();
    let unknown = |e| match e {
        ConditionError::UnknownName { name, .. } => name,
        other => panic!("{other:?}"),
    };
    assert_eq!(unknown(compile("evnt.path == 'a'")), "evnt");
    // Not reached when it runs, found all the same.
    assert_eq!(unknown(compile("true || nope == 1")), "nope");
    assert_eq!(unknown(compile("event.lines.exists(l, m == 'x')")), "m");
    // An id with a dash is a subtraction.
    assert_eq!(unknown(compile("steps.run-tests.outcome == 'x'")), "tests");
    assert_eq!(
        compile("lower(event.path) == 'a'"),
        ConditionError::UnknownFunction {
            name: "lower".into()
        }
    );
    assert_eq!(
        compile("contains(event.path, 'a')"),
        ConditionError::WriteAsMethod {
            name: "contains".into()
        }
    );
    for no_such in ["success(1) == 1", "event.path.failure()"] {
        let error = compile(no_such);
        let unknown = matches!(error, ConditionError::UnknownFunction { .. });
        assert!(unknown, "{no_such}: {error}");
    }
    assert!(matches!(
        compile("event.path =="),
        ConditionError::Syntax { .. }
    ));
}

#[test]
fn a_failure_is_not_false() {
    assert!(matches!(
        holds("event.pth == 'a'"),
        Err(ConditionError::Failed { .. })
    ));
    assert!(matches!(
        holds("event.path"),
        Err(ConditionError::NotABool { .. })
    ));
}

/// The CEL crate has no memory limit: either of these builds 64 MB there.
#[test]
fn an_expression_that_would_eat_the_memory_is_refused() {
    let mut map = String::from("event.s");
    for _ in 0..22 {
        map = format!("[{map}].map(v, v + v)[0]");
    }
    let mut exists = String::from("size(v21) > 0");
    for i in (1..22).rev() {
        exists = format!("[v{0} + v{0}].exists(v{i}, {exists})", i - 1);
    }
    for text in [
        format!("size({map}) > 0"),
        format!("[event.s].exists(v0, {exists})"),
        "event.lines.map(l, l + l).size() > 0".into(),
    ] {
        assert_eq!(holds(&text), Err(ConditionError::BuildsData), "{text}");
    }
    let sum = vec!["event.s"; 18].join(" + ");
    assert_eq!(holds(&sum), Err(ConditionError::ManySums));
    assert_eq!(
        holds(&format!("true{}", " || true".repeat(1_000))),
        Err(ConditionError::TooLong)
    );
}

#[test]
fn a_slow_expression_is_stopped() {
    let rounds = "event.many.all(a, event.many.all(b, a + b >= 0))";
    assert_eq!(holds(rounds), Err(ConditionError::TooSlow));
}

/// This test's thread has a tokio worker's stack, 2 MiB: 13 brackets
/// overflowed it before the parser had a stack of its own, and 48 levels of
/// a list while it ran.
#[test]
fn no_shape_nests_into_a_stack_overflow() {
    let around = |open: &str, n: usize, close: &str| {
        format!("{}event.path{}", open.repeat(n), close.repeat(n))
    };
    type Shape = fn(&dyn Fn(&str, usize, &str) -> String, usize) -> String;
    let shapes: [Shape; 10] = [
        |a, n| a("(", n, ")"),
        |a, n| a("[", n, "]"),
        |a, n| a("{1:", n, "}"),
        |a, n| a("!", n, ""),
        |a, n| a("true ? event.path : ", n, ""),
        |a, n| a("event.lines.exists(l, ", n, ")"),
        |a, n| a("", n, " + 'a'"),
        |a, n| a("", n, ".a"),
        |a, n| a("", n, "[0]"),
        |a, n| a("", n, ".size()"),
    ];
    for shape in shapes {
        for n in [1, 10, 19, 20, 21, 50, 95, 96, 100, 500, 4_000] {
            let _ = holds(&shape(&around, n));
        }
    }
    assert_eq!(holds(&around("[", 30, "]")), Err(ConditionError::TooDeep));
}

#[test]
fn a_long_list_of_alternatives_is_not_deep() {
    let any = format!(
        "event.path == 'x'{}",
        " || event.path == 'src/a.rs'".repeat(60)
    );
    assert_eq!(holds(&any), Ok(true));
}

#[test]
fn a_value_comes_out_as_json() {
    let value = |text| {
        let c = Condition::compile(text, &NAMES).unwrap();
        let clock = Clock::new();
        c.value(&Data::new(&clock, &data(), JobStatus::Success))
            .unwrap()
    };
    assert_eq!(value("event.lines"), json!(["ok", "ERROR x"]));
    assert_eq!(value("steps.test.outputs.json"), json!({ "ours": true }));
    assert_eq!(value("size(event.lines)"), json!(2));
    assert_eq!(value("event.many[2] + 1"), json!(3));
}

#[test]
fn the_paths_it_reads_are_listed() {
    let c = Condition::compile(
        "steps.test.outcome == 'x' && event.runs.exists(r, r.name == 'ci')",
        &NAMES,
    );
    let paths = c.unwrap().paths();
    let has = |p: &[&str]| paths.iter().any(|got| got == p);
    assert!(has(&["steps", "test", "outcome"]), "{paths:?}");
    assert!(has(&["event", "runs"]), "{paths:?}");
}

#[test]
fn a_question_about_the_job_is_found_wherever_it_is() {
    for (text, asks) in [
        ("failure()", true),
        ("[failure()].exists(f, f)", true),
        ("{'a': always()}.a", true),
        ("event.failure == 'x'", false),
    ] {
        let c = Condition::compile(text, &NAMES).ok();
        if let Some(c) = c {
            assert_eq!(c.asks_status(), asks, "{text}");
        } else {
            assert!(text.starts_with('['), "a loop over what it makes: {text}");
        }
    }
}
