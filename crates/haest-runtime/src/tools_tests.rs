use std::collections::HashMap;

use haest_core::ToolRef;
use haest_tools::{DEFAULT_IMAGE_MODEL, DEFAULT_IMAGE_MODELS};

use super::*;

fn names(tools: &[ToolRef]) -> Vec<String> {
    tools.iter().map(|t| t.name().to_string()).collect()
}

/// The own tools `picked` names, with no jobs and no image.
fn build(picked: &BuiltinTools) -> Tools {
    let skills = Skills::new(haest_core::MemFs::new());
    own_tools(
        picked,
        BuiltinOptions::new(),
        TaskBoard::default(),
        skills,
        None,
    )
}

fn image_on() -> Settings {
    Settings {
        image: true,
        ..crate::testkit::settings()
    }
}

/// The `[timeouts]` Bash settings reach the tool the model sees.
#[test]
fn bash_says_the_configured_timeouts() {
    let s = Settings {
        timeouts: haest_settings::TimeoutSettings {
            bash: std::time::Duration::from_secs(300),
            bash_max: std::time::Duration::from_secs(1_800),
            ..Default::default()
        },
        ..crate::testkit::settings()
    };
    let bash_only = BuiltinTools::from_words(["bash"]).unwrap();
    let skills = Skills::new(haest_core::MemFs::new());
    let base = crate::caps::builtin_options(&s, None);
    let tools = own_tools(&bash_only, base, TaskBoard::default(), skills, None);
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
    assert!(
        bash.description()
            .contains("Default timeout 300s, max 1800s"),
        "{}",
        bash.description()
    );
}

#[test]
fn every_tools_word_picks_a_built_in_and_every_built_in_has_a_word() {
    for word in BuiltinTools::WORDS {
        let one = BuiltinTools::from_words([*word]).unwrap();
        assert!(!build(&one).is_empty(), "{word} picks nothing");
    }
    for tool in build(&BuiltinTools::ALL) {
        let builtin = haest_tools::BuiltinTool::of(tool.name());
        assert!(
            builtin.is_some_and(|b| BuiltinTools::WORDS.contains(&b.as_str())),
            "{}",
            tool.name()
        );
    }
}

#[test]
fn task_and_skill_tools_follow_their_switches() {
    assert!(build(&BuiltinTools::NONE).is_empty());
    let with = names(&build(&BuiltinTools {
        tasks: true,
        skill: true,
        ..BuiltinTools::NONE
    }));
    assert!(
        with.contains(&"Skill".to_string()) && with.len() > 1,
        "{with:?}"
    );
    assert!(!with.contains(&"Read".to_string()));
}

#[test]
fn generate_image_needs_the_switch_and_a_key_the_host_answers_and_says_when_it_has_none() {
    let keys = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    let with_key = keys(&[("OPENROUTER_API_KEY", "k")]);
    let off = crate::testkit::settings();
    assert!(image_options(&off, &with_key).unwrap().is_none());
    assert_eq!(
        image_options(&image_on(), &keys(&[])).unwrap_err(),
        NoImage::NoKey
    );
    let opts = image_options(&image_on(), &with_key).unwrap().unwrap();
    assert_eq!(opts.base_url(), haest_core::__private::OPENROUTER_URL);
    assert_eq!(opts.model(), DEFAULT_IMAGE_MODEL);
    assert_eq!(opts.models(), DEFAULT_IMAGE_MODELS);
    let local = keys(&[
        ("OPENROUTER_API_KEY", "k"),
        ("OPENROUTER_BASE_URL", "http://l/v1"),
    ]);
    let opts = image_options(&image_on(), &local).unwrap().unwrap();
    assert_eq!(opts.base_url(), "http://l/v1");
}

/// The host could not read `failed` (its command failed); every other
/// OpenRouter name is there.
struct Unreadable(&'static str);

impl KeySource for Unreadable {
    fn key(&self, name: &str) -> Option<String> {
        (name == "OPENROUTER_API_KEY" && self.0 != name).then(|| "k".to_string())
    }

    fn why_none(&self, name: &str) -> Option<String> {
        (name == self.0).then(|| format!("{name}_COMMAND: exit 3"))
    }
}

/// A key or base URL the host could not read leaves GenerateImage out with
/// the host's reason: OpenRouter's own URL never stands in for a gateway
/// the host meant.
#[test]
fn generate_image_with_an_unreadable_key_or_base_url_says_why_and_is_left_out() {
    for failed in ["OPENROUTER_API_KEY", "OPENROUTER_BASE_URL"] {
        let why = image_options(&image_on(), &Unreadable(failed))
            .map(|o| o.map(|o| o.base_url().to_string()))
            .expect_err(failed);
        assert_eq!(
            why,
            NoImage::Unreadable(format!("{failed}_COMMAND: exit 3"))
        );
    }
}

#[test]
fn the_image_settings_put_the_chosen_model_first_once() {
    let key = HashMap::from([("OPENROUTER_API_KEY".to_string(), "k".to_string())]);
    let with = |model: Option<&str>, others: Option<Vec<&str>>| {
        let s = Settings {
            image_model: model.map(String::from),
            image_models: others.map(|o| o.into_iter().map(String::from).collect()),
            ..image_on()
        };
        image_options(&s, &key).unwrap().unwrap().models().to_vec()
    };
    assert_eq!(with(None, None), DEFAULT_IMAGE_MODELS);
    let chosen = with(Some("x/pic"), Some(vec!["a/one", "x/pic", "b/two"]));
    assert_eq!(chosen, ["x/pic", "a/one", "b/two"]);
    assert_eq!(with(Some("x/pic"), Some(vec![])), ["x/pic"]);
    let first = with(Some("x/pic"), None);
    assert_eq!(first[0], "x/pic");
    assert_eq!(first.len(), DEFAULT_IMAGE_MODELS.len() + 1);
}
