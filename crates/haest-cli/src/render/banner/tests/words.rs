//! What the banner's model row says: the effort as an effort, and the
//! workspace as its setting's word and what it does with the edits.

use super::*;

/// Every effort reads as one, never a bare word beside the model; none
/// (`Effort::Off`, whatever its word) reads as no effort, not as a level.
#[test]
fn the_effort_reads_as_an_effort() {
    for &word in haest::Effort::WORDS {
        let said = effort(word);
        assert!(said.contains(word) && said.contains("effort"), "{said}");
    }
    let off = effort(haest::Effort::Off.as_str());
    assert_ne!(off, format!("{} effort", haest::Effort::Off), "{off}");
    let row = text_rows(&welcome(), None)[1].text();
    assert!(row.contains(&effort("low")), "{row}");
}

/// Each workspace is its setting's word (`-w sandbox`), then what it does
/// with the edits; the sandbox's says what keeps them (`/apply`).
#[test]
fn the_workspace_is_its_settings_word_then_what_it_does() {
    for mode in [
        WorkspaceMode::Sandbox,
        WorkspaceMode::Real,
        WorkspaceMode::Shut,
    ] {
        let said = workspace(mode);
        let (word, meaning) = said.split_once(": ").unwrap_or_default();
        assert_eq!(word, mode.to_string(), "{said}");
        assert!(!meaning.is_empty(), "{said}");
    }
    assert!(workspace(WorkspaceMode::Sandbox).contains("/apply"));
}

/// At 50 columns, beside every mascot, a sandbox's row keeps what it means
/// on one row: it breaks after `sandbox:` where it must, never inside it.
#[test]
fn at_50_columns_what_the_sandbox_means_stays_on_one_row() {
    let sandbox = Welcome {
        workspace: WorkspaceMode::Sandbox,
        ..welcome()
    };
    let text = text_rows(&sandbox, Some("~/p/work (main)".into()));
    let (_, meaning) = workspace(WorkspaceMode::Sandbox)
        .split_once(": ")
        .map(|(w, m)| (w.to_owned(), m.to_owned()))
        .unwrap_or_default();
    for mascot in ALL {
        let art = mascot.rows(None);
        let rows = beside(Some((&art, mascot.width())), &text, 49);
        let rows: Vec<String> = rows.iter().map(Line::text).collect();
        assert!(
            rows.iter().any(|r| r.ends_with(&meaning)),
            "{mascot:?}: {rows:#?}"
        );
        assert!(
            rows.iter().any(|r| r.contains(&effort("low"))),
            "{mascot:?}: {rows:#?}"
        );
    }
}
