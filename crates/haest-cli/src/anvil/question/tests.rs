//! What a typed line does to a block being asked: every answer is the
//! stamp the anvil-md crate writes for it, every refusal asks the same
//! thing again.

use anvil_md::{Answer, Block, Fence, StampOptions, parse};

use super::{Question, Taken};

fn block(src: &str) -> Block {
    parse(src, Fence::Complete).blocks.remove(0)
}

/// The crate's own stamp of `answer` to `block`.
fn crates_stamp(block: &Block, answer: &Answer) -> String {
    block.stamp(answer, &StampOptions::new()).unwrap().to_xml()
}

fn pick(values: &[&str]) -> Answer {
    Answer::Pick(values.iter().map(|v| (*v).to_owned()).collect())
}

/// `lines` typed in turn: the stamp the last one made. Panics on a refusal.
fn answered(question: &mut Question<'_>, lines: &[&str]) -> String {
    let mut last = None;
    for line in lines {
        match question.take(line) {
            Taken::Next => {}
            Taken::Refused(why) => panic!("{line:?} refused: {why}"),
            Taken::Stamped(stamp, _) => last = Some(stamp.to_xml()),
        }
    }
    last.expect("never stamped")
}

/// `line` is refused, and the same step is asked again.
fn refused(question: &mut Question<'_>, line: &str) -> String {
    let asked = question.ask();
    let Taken::Refused(why) = question.take(line) else {
        panic!("{line:?} was taken");
    };
    assert_eq!(question.ask(), asked, "{line:?} moved the question on");
    why
}

const ENV: &str = "@choice id=env\n? Deploy where?\n- prod | Production\n- stage | Staging";

#[test]
fn an_answered_choice_is_exactly_the_crates_stamp() {
    let env = block(ENV);
    for drawn in [true, false] {
        let mut question = Question::new(&env, drawn);
        let stamp = answered(&mut question, &["2\n"]);
        assert_eq!(stamp, crates_stamp(&env, &pick(&["stage"])));
    }
}

/// A row number that is not a row, or Enter with nothing checked, is
/// refused; so is a many-pick the block's bounds refuse (too few).
#[test]
fn an_answer_the_block_refuses_is_said_and_asked_again() {
    let env = block(ENV);
    let mut question = Question::new(&env, true);
    for line in ["3", "zero", ""] {
        refused(&mut question, line);
    }
    let alerts = block(
        "@choice id=alerts select=many min=2 max=3\n? Alerts?\n- email | Email\n- push | Push\n- sms | SMS\n- call | Call",
    );
    let mut question = Question::new(&alerts, true);
    refused(&mut question, "1");
    refused(&mut question, "1, 2, 3, 4");
    let stamp = answered(&mut question, &["1, 3"]);
    assert_eq!(stamp, crates_stamp(&alerts, &pick(&["email", "sms"])));
}

/// Enter keeps what `default=` checked.
#[test]
fn enter_keeps_the_default() {
    let alerts = block(
        "@choice id=alerts select=many default=email,push\n? Alerts?\n- email | Email\n- push | Push\n- sms | SMS",
    );
    let mut question = Question::new(&alerts, true);
    let stamp = answered(&mut question, &[""]);
    assert_eq!(stamp, crates_stamp(&alerts, &pick(&["email", "push"])));
}

/// A pick that holds a `!` row is asked a second time: anything but the
/// confirming word picks nothing.
#[test]
fn a_destructive_pick_is_asked_twice() {
    let kind =
        block("@choice id=kind\n? Build what?\n- site | Site\n- !scrap | Start from scratch");
    let mut question = Question::new(&kind, true);
    assert!(matches!(question.take("2"), Taken::Next));
    assert!(matches!(question.take("no"), Taken::Refused(_)));
    let stamp = answered(&mut question, &["2", "yes"]);
    assert_eq!(stamp, crates_stamp(&kind, &pick(&["scrap"])));
}

/// A field whose check fails is refused and asked again; the stamp holds
/// what was typed once each field took it.
#[test]
fn a_field_that_fails_its_check_is_asked_again() {
    let booking = block(
        "@input id=booking\n? Who is coming?\n_ phone* | text | Mobile | | pattern=\\d{10} | error=Ten digits\n_ seats* | number | Seats | | min=1 | max=40\n_ note | text | Note",
    );
    let mut question = Question::new(&booking, true);
    let why = refused(&mut question, "07012");
    assert!(why.contains("Ten digits"), "{why}");
    assert!(matches!(question.take("0701234567"), Taken::Next));
    refused(&mut question, "99");
    refused(&mut question, "");
    let stamp = answered(&mut question, &["4", ""]);
    let typed = [("phone", "0701234567"), ("seats", "4")];
    let fields = typed.map(|(k, v)| (k.to_owned(), v.to_owned())).into();
    assert_eq!(stamp, crates_stamp(&booking, &Answer::Input(fields)));
}

/// A secret is typed hidden, and its stamp masks it.
#[test]
fn a_secret_is_typed_hidden_and_never_stamped() {
    let token = block("@input id=api\n? Key?\n_ name | text | Name\n_ token* | secret | API key");
    let mut question = Question::new(&token, true);
    assert!(!question.hidden());
    assert!(matches!(question.take("ci"), Taken::Next));
    assert!(question.hidden());
    let stamp = answered(&mut question, &["sk-live-123"]);
    assert!(!stamp.contains("sk-live-123"), "{stamp}");
}

/// Each dial takes a whole notch in range; Enter keeps the one written.
#[test]
fn a_scale_takes_a_notch_per_dial_in_range() {
    let tone = block(
        "@scale id=tone steps=5\n? Set the dials\n% formal | Formal | Playful | 2\n% dense | Dense | Airy | 3",
    );
    let mut question = Question::new(&tone, true);
    for line in ["0", "6", "2.5", "loud"] {
        refused(&mut question, line);
    }
    let stamp = answered(&mut question, &["", "5"]);
    let notches = [("formal", 2), ("dense", 5)]
        .map(|(k, v)| (k.to_owned(), v))
        .into();
    assert_eq!(stamp, crates_stamp(&tone, &Answer::Scale(notches)));
}
