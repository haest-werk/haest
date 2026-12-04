//! The pane on a screen that just changed its width.

use super::*;

/// The first draw after the screen narrowed measures the pane at the new
/// width: a composer line that now takes two rows gets both.
#[test]
fn the_first_draw_after_a_resize_measures_the_pane_at_the_new_width() {
    let mut app = app(40, 10);
    typed(&mut app, &"a".repeat(30));
    app.inline.screen_mut().resize(20, 10);
    app.draw(Instant::now()).unwrap();
    let shown = pane(&app);
    assert_eq!(shown.matches('a').count(), 30, "{shown}");
}

/// An answer that comes right after the screen narrowed (a list item whole
/// in its first piece) is drawn at the new width: the item's rows under
/// its first are indented under its text, not cut from a wider row.
#[test]
fn an_answer_right_after_a_resize_is_drawn_at_the_new_width() {
    let inline = Inline::new(TestBackend::new(40, 10)).unwrap();
    let mut app = App::new(inline, Composer::new(None), true);
    app.draw(Instant::now()).unwrap();
    app.inline.screen_mut().resize(20, 10);
    let text = "- one two three four five six seven eight nine\n- next\n";
    app.receive(Handoff::Answer(text.into())).unwrap();
    app.draw(Instant::now()).unwrap();
    let said = transcript(&app);
    let five = said.iter().find(|row| row.contains("five"));
    assert!(five.is_some_and(|row| row.starts_with("  ")), "{said:?}");
}
