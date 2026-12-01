//! Whether a program's input fits a tool's schema, as far as its top level
//! says: what [`Shape::fit`] refuses never runs.

use haest_core::{__private::fit_input, tool::JsonMap};

use super::Shape;

impl Shape {
    /// Whether `input` fits the tool's input schema, as far as the top
    /// level says ([`fit_input`]): every required field there (as `null`
    /// only where its schema takes null), no field it does not name (unless
    /// it takes any, or an `allOf` / `anyOf` / `oneOf` / `$ref` beside them
    /// may name more), each value one of its `enum` (a number by its value)
    /// and of its `type` (a number or a flag as text passes; `null` is left
    /// out). Err says what is wrong, after the tool's name; the caller adds
    /// the signature.
    pub(crate) fn fit(&self, input: &JsonMap) -> Result<(), String> {
        fit_input(&self.parameters, input).map_err(|wrong| format!("{}: {wrong}", self.name))
    }
}
