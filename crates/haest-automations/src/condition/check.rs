//! What is checked about an expression before it ever runs. The CEL crate
//! finds an unknown name only when it reaches it, and does not limit memory:
//! 391 characters of nested `map` build a 64 MB string. So the syntax tree is
//! walked once here.

use cel::{
    Env,
    common::ast::{CallExpr, ComprehensionExpr, EntryExpr, Expr},
};

use super::ConditionError;

/// How deep an expression may nest. Running one takes some 40 KB of stack a
/// level in a debug build: 48 levels overflow a tokio worker's 2 MiB
/// (measured), and the caller has used some of it already.
const MAX_DEPTH: usize = 20;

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
    }
    .expr(expr)
}

struct Walk<'a> {
    names: &'a [&'a str],
    env: &'a Env,
    /// The variables of the loops around this place.
    bound: Vec<&'a str>,
    depth: usize,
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
            Expr::Select(select) => self.expr(&select.operand.expr),
            Expr::Call(call) => self.call(call),
            Expr::List(list) => list.elements.iter().try_for_each(|e| self.expr(&e.expr)),
            Expr::Map(map) => (map.entries.iter()).try_for_each(|entry| self.entry(&entry.expr)),
            Expr::Struct(made) => {
                (made.entries.iter()).try_for_each(|entry| self.entry(&entry.expr))
            }
            Expr::Comprehension(each) => self.each(each),
            Expr::Literal(_) | Expr::Unspecified => Ok(()),
        }
    }

    fn entry(&mut self, entry: &'a EntryExpr) -> Result<(), ConditionError> {
        match entry {
            EntryExpr::StructField(field) => self.expr(&field.value.expr),
            EntryExpr::MapEntry(entry) => {
                self.expr(&entry.key.expr)?;
                self.expr(&entry.value.expr)
            }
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

    fn call(&mut self, call: &'a CallExpr) -> Result<(), ConditionError> {
        let name = call.func_name.as_str();
        if call.target.is_none() && METHODS.contains(&name) {
            return Err(ConditionError::WriteAsMethod {
                name: name.to_string(),
            });
        }
        // An operator's name (`_||_`, `@not_strictly_false`) cannot be typed.
        let typed = name.starts_with(|c: char| c.is_ascii_alphabetic());
        if typed && !STATUS.contains(&name) && self.env.function(name).is_none() {
            return Err(ConditionError::UnknownFunction {
                name: name.to_string(),
            });
        }
        if let Some(target) = &call.target {
            self.expr(&target.expr)?;
        }
        call.args.iter().try_for_each(|a| self.expr(&a.expr))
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

/// Whether `expr` asks how the job stands (`failure()`, `always()`).
pub(super) fn asks_status(expr: &Expr) -> bool {
    match expr {
        Expr::Call(call) => {
            (call.target.is_none() && STATUS.contains(&call.func_name.as_str()))
                || (call.target.iter().map(|t| &**t).chain(&call.args))
                    .any(|part| asks_status(&part.expr))
        }
        Expr::Select(select) => asks_status(&select.operand.expr),
        Expr::Comprehension(each) => asks_status(&each.loop_step.expr),
        _ => false,
    }
}

/// Every name `expr` reads with the fields written after it, a loop's own
/// variables aside.
pub(super) fn paths(expr: &Expr) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    collect(expr, &mut found);
    found
}

fn collect(expr: &Expr, found: &mut Vec<Vec<String>>) {
    if let Some(path) = path(expr) {
        found.push(path);
        return;
    }
    match expr {
        Expr::Select(select) => collect(&select.operand.expr, found),
        Expr::Call(call) => {
            for part in call.target.iter().map(|t| &**t).chain(&call.args) {
                collect(&part.expr, found);
            }
        }
        Expr::List(list) => list.elements.iter().for_each(|e| collect(&e.expr, found)),
        Expr::Map(map) => map.entries.iter().for_each(|e| entry(&e.expr, found)),
        Expr::Struct(made) => made.entries.iter().for_each(|e| entry(&e.expr, found)),
        Expr::Comprehension(each) => {
            collect(&each.iter_range.expr, found);
            let mut inside = Vec::new();
            for part in [
                &each.accu_init,
                &each.loop_cond,
                &each.loop_step,
                &each.result,
            ] {
                collect(&part.expr, &mut inside);
            }
            let own = [
                Some(&each.iter_var),
                each.iter_var2.as_ref(),
                Some(&each.accu_var),
            ];
            inside.retain(|path| !own.contains(&path.first()));
            found.append(&mut inside);
        }
        Expr::Ident(_) | Expr::Literal(_) | Expr::Unspecified => {}
    }
}

fn entry(entry: &EntryExpr, found: &mut Vec<Vec<String>>) {
    match entry {
        EntryExpr::StructField(field) => collect(&field.value.expr, found),
        EntryExpr::MapEntry(entry) => {
            collect(&entry.key.expr, found);
            collect(&entry.value.expr, found);
        }
    }
}

/// `a.b.c` and nothing else.
fn path(expr: &Expr) -> Option<Vec<String>> {
    match expr {
        Expr::Ident(name) => Some(vec![name.clone()]),
        Expr::Select(select) => {
            let mut path = path(&select.operand.expr)?;
            path.push(select.field.clone());
            Some(path)
        }
        _ => None,
    }
}
