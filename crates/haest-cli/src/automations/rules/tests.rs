use super::*;

fn places(dir: &Path) -> Places {
    Places {
        files: dir.join("config/automations"),
        kept: dir.join("data/automations"),
        control: dir.join("control"),
        config_dir: dir.join("config"),
        data_dir: dir.join("data"),
        home: dir.to_path_buf(),
        cwd: dir.to_path_buf(),
        env: Vec::new(),
    }
}

/// Only the approved text runs, whatever the file says since.
#[test]
fn an_edit_asks_again_and_what_is_over_does_not_start_anew() {
    let dir = tempfile::tempdir().unwrap();
    let at = places(dir.path());
    let now = || at.rules().unwrap().remove("a").unwrap();
    let file = at.files.join("a.yml");

    write(&file, "one").unwrap();
    assert_eq!((now().standing(), now().runs()), (Standing::New, None));
    at.approve("a", "one").unwrap();
    assert_eq!(now().standing(), Standing::Approved);

    write(&file, "two").unwrap();
    assert_eq!(now().standing(), Standing::Changed);
    assert_eq!(now().runs().unwrap().text, "one");
    assert_eq!(now().text(), "one", "what runs is what is shown");

    fs::remove_file(&file).unwrap();
    assert_eq!((now().standing(), now().runs()), (Standing::Gone, None));
    write(&file, "one").unwrap();
    assert_eq!(now().standing(), Standing::Approved, "it is back");

    at.end("a").unwrap();
    assert_eq!((now().standing(), now().runs()), (Standing::Ended, None));
    write(&file, "three").unwrap();
    assert_eq!(now().standing(), Standing::New);
    at.approve("a", "three").unwrap();
    assert_eq!(now().standing(), Standing::Approved);
    at.revoke("a").unwrap();
    at.revoke("a").unwrap();
    assert_eq!(now().standing(), Standing::New);
}

#[test]
fn a_file_is_called_as_its_rule_and_an_editor_s_own_are_none() {
    let yaml = "name: a\non: workflow_dispatch\nsteps: [{ run: date }]\n";
    assert!(rule("a", yaml).is_ok());
    assert!(rule("b", yaml).unwrap_err().contains("call the file a.yml"));

    let dir = tempfile::tempdir().unwrap();
    for name in ["a.yml", "b.yaml", ".#a.yml", "c.txt", "d.yml~"] {
        fs::write(dir.path().join(name), yaml).unwrap();
    }
    let names: Vec<_> = yaml_files(dir.path()).unwrap().into_keys().collect();
    assert_eq!(names, ["a", "b"]);
    assert!(yaml_files(&dir.path().join("none")).unwrap().is_empty());
}

/// The page's rules are read as the supervisor would.
#[test]
fn every_rule_in_the_docs_reads() {
    let docs = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/permanent-automations.md"
    );
    let docs = fs::read_to_string(docs).unwrap();
    let rules: Vec<_> = (docs.split("```yaml\n").skip(1))
        .map(|part| part.split("```").next().unwrap())
        .collect();
    assert!(rules.len() >= 3, "{}", rules.len());
    for yaml in rules {
        if let Err(why) = Rule::from_yaml(yaml, &host()) {
            panic!("{why}\n{yaml}");
        }
    }
}
