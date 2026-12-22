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

/// The rule `a`, that runs `run`.
fn yaml(run: &str) -> String {
    format!("name: a\non: workflow_dispatch\nsteps: [{{ run: {run} }}]\n")
}

/// Only the approved text runs, whatever the file says since.
#[test]
fn an_edit_asks_again_and_what_is_over_does_not_start_anew() {
    let dir = tempfile::tempdir().unwrap();
    let at = places(dir.path());
    let now = || at.rules().unwrap().remove("a").unwrap();
    let file = at.files.join("a.yml");
    let [one, two, three] = ["one", "two", "three"].map(yaml);

    write(&file, &one).unwrap();
    assert_eq!((now().standing(), now().runs()), (Standing::New, None));
    at.approve("a", &one).unwrap();
    assert_eq!(now().standing(), Standing::Approved);

    write(&file, &two).unwrap();
    assert_eq!(now().standing(), Standing::Changed);
    assert_eq!(now().runs().unwrap().text, one);
    assert_eq!(now().text(), one, "what runs is what is shown");

    fs::remove_file(&file).unwrap();
    assert_eq!((now().standing(), now().runs()), (Standing::Gone, None));
    write(&file, &one).unwrap();
    assert_eq!(now().standing(), Standing::Approved, "it is back");

    assert!(!at.end(&rule("a", &two).unwrap()).unwrap());
    assert_eq!(now().standing(), Standing::Approved, "another one is over");
    assert!(at.end(&rule("a", &one).unwrap()).unwrap());
    assert_eq!((now().standing(), now().runs()), (Standing::Ended, None));
    write(&file, &three).unwrap();
    assert_eq!(now().standing(), Standing::New);
    at.approve("a", &three).unwrap();
    assert_eq!(now().standing(), Standing::Approved);
    at.revoke("a").unwrap();
    at.revoke("a").unwrap();
    assert_eq!(now().standing(), Standing::New);
    assert!(at.end(&rule("a", &three).unwrap()).unwrap());
}

/// Nor does it hide the rest, or take its own approval away.
#[test]
fn a_file_that_does_not_read_stops_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let at = places(dir.path());
    for name in ["a", "b"] {
        write(&at.files.join(format!("{name}.yml")), "x").unwrap();
        at.approve(name, "x").unwrap();
    }
    fs::write(at.files.join("a.yml"), b"\xff").unwrap();
    fs::create_dir(at.files.join("dir.yml")).unwrap();
    std::os::unix::fs::symlink("nowhere", at.files.join("link.yml")).unwrap();
    let rules = at.rules().unwrap();
    assert_eq!(rules.keys().collect::<Vec<_>>(), ["a", "b"]);
    assert!(rules["a"].problem.as_ref().unwrap().contains("a.yml"));
    assert_eq!(rules["a"].standing(), Standing::Changed);
    assert!(rules["a"].runs().is_some());
    assert_eq!(rules["b"].standing(), Standing::Approved);
}

#[test]
fn a_file_is_called_as_its_rule_and_an_editor_s_own_are_none() {
    let yaml = yaml("date");
    assert!(rule("a", &yaml).is_ok());
    assert!(
        rule("b", &yaml)
            .unwrap_err()
            .contains("call the file a.yml")
    );

    let dir = tempfile::tempdir().unwrap();
    for name in ["a.yml", "b.yaml", ".#a.yml", "c.txt", "d.yml~"] {
        fs::write(dir.path().join(name), &yaml).unwrap();
    }
    let names: Vec<_> = yaml_files(dir.path()).unwrap().into_keys().collect();
    assert_eq!(names, ["a", "b"]);
    assert!(yaml_files(&dir.path().join("none")).unwrap().is_empty());
    for (name, good) in [
        ("a-b_1", true),
        ("x;curl evil", false),
        ("$(x)", false),
        ("-x", false),
        ("", false),
    ] {
        assert_eq!(is_name(name), good, "{name}");
    }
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
