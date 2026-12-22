//! What is checked about an expression before it ever runs. The CEL crate
//! finds an unknown name only when it reaches it, and does not limit memory:
//! 391 characters of nested `map` build a 64 MB string. So the syntax tree is
//! walked once here.

use cel::{
    Env,
    common::ast::{CallExpr, ComprehensionExpr, EntryExpr, Expr, LiteralValue},
};

use super::ConditionError;

/// How deep an expression may nest. Running one takes some 40 KB of stack a
/// level in a debug build: 48 levels overflow a tokio worker's 2 MiB
/// (measured), and the caller has used some of it already.
const MAX_DEPTH: usize = 20;

/// The most sums in one expression: without a name for a value of its own,
/// what `+` builds is at most this many times what is there.
const MAX_SUMS: usize = 16;

/// The functions of ours, all without arguments.
const STATUS: [&str; 4] = ["success", "failure", "cancelled", "always"];

/// The functions GitHub calls with the text first and CEL calls on the text.
const METHODS: [&str; 3] = ["contains", "startsWith", "endsWith"];

/// Every name in `expr` is one of `names` (or a loop's own), every function
/// is known, and no loop builds data.
pub(super) fn check(expr: &Expr, names: &[&str], env: &Env) -> Result<(), ConditionError> {
    Walk {
        names,
        env,
        bound: Vec::new(),
        depth: 0,
        sums: 0,
    }
    .expr(expr)
}

struct Walk<'a> {
    names: &'a [&'a str],
    env: &'a Env,
    /// The variables of the loops around this place.
    bound: Vec<&'a str>,
    depth: usize,
    sums: usize,
}

impl<'a> Walk<'a> {
    fn expr(&mut self, expr: &'a Expr) -> Result<(), ConditionError> {
        if self.depth == MAX_DEPTH {
            return Err(ConditionError::TooDeep);
        }
        self.depth += 1;
        self.parts(expr)?;
        self.depth -= 1;
        Ok(())
    }

    fn parts(&mut self, expr: &'a Expr) -> Result<(), ConditionError> {
        match expr {
            Expr::Ident(name) => self.name(name),
            Expr::Call(call) => {
                self.call(call)?;
                children(expr).into_iter().try_for_each(|e| self.expr(e))
            }
            Expr::Comprehension(each) => self.each(each),
            other => children(other).into_iter().try_for_each(|e| self.expr(e)),
        }
    }

    fn name(&self, name: &str) -> Result<(), ConditionError> {
        if self.bound.contains(&name) || self.names.contains(&name) {
            return Ok(());
        }
        Err(ConditionError::UnknownName {
            name: name.to_string(),
            known: self.names.iter().map(ToString::to_string).collect(),
        })
    }

    /// Whether the call itself is one there is.
    fn call(&mut self, call: &CallExpr) -> Result<(), ConditionError> {
        let name = call.func_name.as_str();
        self.sums += usize::from(name == "_+_");
        if self.sums > MAX_SUMS {
            return Err(ConditionError::ManySums);
        }
        if is_status(call) {
            return Ok(());
        }
        if call.target.is_none() && METHODS.contains(&name) {
            return Err(ConditionError::WriteAsMethod {
                name: name.to_string(),
            });
        }
        // An operator's name (`_||_`, `@not_strictly_false`) cannot be typed.
        let typed = name.starts_with(|c: char| c.is_ascii_alphabetic());
        if typed && self.env.function(name).is_none() {
            return Err(ConditionError::UnknownFunction {
                name: name.to_string(),
            });
        }
        Ok(())
    }

    /// `exists`, `all`, `filter` and the like, which the parser turns into a
    /// loop with an accumulator.
    fn each(&mut self, each: &'a ComprehensionExpr) -> Result<(), ConditionError> {
        if !self.given(&each.iter_range.expr) || collects_other(each) {
            return Err(ConditionError::BuildsData);
        }
        self.expr(&each.iter_range.expr)?;
        self.expr(&each.accu_init.expr)?;
        let outer = self.bound.len();
        self.bound.push(&each.iter_var);
        self.bound.extend(each.iter_var2.as_deref());
        self.bound.push(&each.accu_var);
        self.expr(&each.loop_cond.expr)?;
        self.expr(&each.loop_step.expr)?;
        self.expr(&each.result.expr)?;
        self.bound.truncate(outer);
        Ok(())
    }

    /// Whether `range` is data that is there already: part of what the
    /// expression was given, or a list written out in it.
    fn given(&self, range: &Expr) -> bool {
        match range {
            Expr::Ident(name) => {
                self.names.contains(&name.as_str()) || self.bound.contains(&name.as_str())
            }
            Expr::Select(select) => self.given(&select.operand.expr),
            Expr::Call(call) if call.func_name == "_[_]" => {
                call.args.first().is_some_and(|of| self.given(&of.expr))
            }
            Expr::List(list) => (list.elements.iter()).all(|e| matches!(e.expr, Expr::Literal(_))),
            _ => false,
        }
    }
}

/// Whether a loop collects anything but its own items: `map` does, `filter`
/// does not.
fn collects_other(each: &ComprehensionExpr) -> bool {
    fn is(expr: &Expr, name: &str) -> bool {
        matches!(expr, Expr::Ident(n) if n == name)
    }
    fn in_step(step: &Expr, each: &ComprehensionExpr) -> bool {
        let Expr::Call(call) = step else { return false };
        if call.func_name == "_+_"
            && let [onto, Expr::List(added)] = [&call.args[0].expr, &call.args[1].expr]
            && is(onto, &each.accu_var)
        {
            return !added.elements.iter().all(|e| is(&e.expr, &each.iter_var));
        }
        call.args.iter().any(|a| in_step(&a.expr, each))
    }
    in_step(&each.loop_step.expr, each)
}

/// `success()` and the like: a function of ours, with nothing in it.
fn is_status(call: &CallExpr) -> bool {
    call.target.is_none() && call.args.is_empty() && STATUS.contains(&call.func_name.as_str())
}

/// What `expr` is made of.
fn children(expr: &Expr) -> Vec<&Expr> {
    fn entry(entry: &EntryExpr) -> Vec<&Expr> {
        match entry {
            EntryExpr::StructField(field) => vec![&field.value.expr],
            EntryExpr::MapEntry(entry) => vec![&entry.key.expr, &entry.value.expr],
        }
    }
    match expr {
        Expr::Select(select) => vec![&select.operand.expr],
        Expr::Call(call) => (call.target.iter().map(|t| &**t).chain(&call.args))
            .map(|part| &part.expr)
            .collect(),
        Expr::List(list) => list.elements.iter().map(|e| &e.expr).collect(),
        Expr::Map(map) => map.entries.iter().flat_map(|e| entry(&e.expr)).collect(),
        Expr::Struct(made) => made.entries.iter().flat_map(|e| entry(&e.expr)).collect(),
        Expr::Comprehension(each) => vec![
            &each.iter_range.expr,
            &each.accu_init.expr,
            &each.loop_cond.expr,
            &each.loop_step.expr,
            &each.result.expr,
        ],
        Expr::Ident(_) | Expr::Literal(_) | Expr::Unspecified => Vec::new(),
    }
}

/// Whether `expr` asks how the job stands (`failure()`, `always()`).
pub(super) fn asks_status(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(call) if is_status(call))
        || children(expr).into_iter().any(asks_status)
}

/// Every name `expr` reads with the fields written after it, a loop's own
/// variables aside.
pub(super) fn paths(expr: &Expr) -> Vec<Vec<String>> {
    if let Some(path) = path(expr) {
        return vec![path];
    }
    let mut parts = children(expr).into_iter();
    // A loop's variables are not there yet where it says what it goes over.
    let first = parts.next().map(paths).unwrap_or_default();
    let mut rest: Vec<_> = parts.flat_map(paths).collect();
    if let Expr::Comprehension(each) = expr {
        let own = [
            Some(&each.iter_var),
            each.iter_var2.as_ref(),
            Some(&each.accu_var),
        ];
        rest.retain(|path| !own.contains(&path.first()));
    }
    first.into_iter().chain(rest).collect()
}

/// `a.b.c`, or the same as `a['b'].c`, and nothing else.
fn path(expr: &Expr) -> Option<Vec<String>> {
    let (of, field) = match expr {
        Expr::Ident(name) => return Some(vec![name.clone()]),
        Expr::Select(select) => (&select.operand.expr, select.field.clone()),
        Expr::Call(call) if call.func_name == "_[_]" => match call.args.as_slice() {
            [of, at] => match &at.expr {
                Expr::Literal(LiteralValue::String(field)) => (&of.expr, field.inner().to_string()),
                _ => return None,
            },
            _ => return None,
        },
        _ => return None,
    };
    let mut path = path(of)?;
    path.push(field);
    Some(path)
}
