//! The `automations` skill haest offers beside the skill files (with the
//! `automations` setting on): the whole syntax of a rule. The tools'
//! descriptions say when to make one; this is loaded when one is written.

use haest_core::skills::{InlineSkill, SkillCard};

const DESCRIPTION: &str = "How to write an automation (AutomationCreate): a rule that waits for something (a command's answer, a line of output, a time, a new item in a list) and then runs steps. Load it before you make or change one.";

/// Every rule in it is read by a test.
pub(super) const BODY: &str = include_str!("skill.md");

/// The `automations` skill.
pub(crate) fn automations_skill() -> InlineSkill {
    let card = SkillCard::new("automations", DESCRIPTION).with_origin("built in");
    InlineSkill::new(card, BODY)
}
