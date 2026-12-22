//! The data under a step's `with` and `env`: JSON with a `${{ }}` for a
//! value. An expression is a whole value and its result stays data: nothing
//! is ever pasted into a text, so nothing in an event can break out of one.

use serde_json::Value as Json;

use super::{
    reader::{At, Reader},
    scope::Scope,
};
use crate::{
    ConditionError,
    condition::{Condition, Data},
    problem::ProblemKind,
    yaml::{Value, plain_json},
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Template {
    Plain(Json),
    Expression(Condition),
    List(Vec<Template>),
    Map(Vec<(String, Template)>),
}

impl Template {
    /// It as a rule has it: a text without its quotes.
    pub(crate) fn written(&self) -> String {
        match self {
            Self::Plain(Json::String(text)) => text.clone(),
            Self::Plain(value) => value.to_string(),
            Self::Expression(expression) => format!("${{{{ {} }}}}", expression.text().trim()),
            Self::List(items) => {
                let items: Vec<_> = items.iter().map(Self::written).collect();
                format!("[{}]", items.join(", "))
            }
            Self::Map(entries) => {
                let entries: Vec<_> = (entries.iter())
                    .map(|(name, value)| format!("{name}: {}", value.written()))
                    .collect();
                format!("{{{}}}", entries.join(", "))
            }
        }
    }

    /// Its value over `data`.
    pub(crate) fn fill(&self, data: &Data<'_>) -> Result<Json, ConditionError> {
        Ok(match self {
            Self::Plain(value) => value.clone(),
            Self::Expression(expression) => expression.value(data)?,
            Self::List(items) => (items.iter())
                .map(|item| item.fill(data))
                .collect::<Result<_, _>>()?,
            Self::Map(entries) => (entries.iter())
                .map(|(name, value)| Ok((name.clone(), value.fill(data)?)))
                .collect::<Result<_, ConditionError>>()?,
        })
    }
}

impl Reader<'_> {
    pub(super) fn template(&mut self, at: &At<'_>, scope: &Scope<'_>) -> Option<Template> {
        match &at.node.value {
            Value::Empty => self.expected(at, "a value"),
            Value::Cut(_) => {
                self.wrong(at, ProblemKind::CutByComment);
                None
            }
            Value::Text(text) | Value::Quoted(text) if text.contains("${{") => {
                self.filled(at, text, scope)
            }
            Value::Text(text) => Some(Template::Plain(plain_json(text))),
            Value::Quoted(text) => Some(Template::Plain(text.as_str().into())),
            Value::List(_) => {
                let items: Vec<_> = (at.items().iter())
                    .map(|item| self.template(item, scope))
                    .collect();
                items.into_iter().collect::<Option<_>>().map(Template::List)
            }
            Value::Map(_) => self.entries(at, scope).map(Template::Map),
        }
    }

    /// Every entry of the map `at`, under any name.
    pub(super) fn entries(
        &mut self,
        at: &At<'_>,
        scope: &Scope<'_>,
    ) -> Option<Vec<(String, Template)>> {
        let fields = self.open_map(at)?;
        let entries: Vec<_> = (fields.all())
            .map(|(name, value)| Some((name.to_string(), self.template(&value, scope)?)))
            .collect();
        entries.into_iter().collect()
    }

    /// A text with a `${{` in it: one expression and nothing else.
    fn filled(&mut self, at: &At<'_>, text: &str, scope: &Scope<'_>) -> Option<Template> {
        let whole = (text.trim().strip_prefix("${{"))
            .and_then(|rest| rest.strip_suffix("}}"))
            .filter(|inner| !inner.contains("${{"));
        let Some(inner) = whole else {
            self.wrong(at, ProblemKind::Interpolated);
            return None;
        };
        self.expression(at, inner, scope).map(Template::Expression)
    }
}
