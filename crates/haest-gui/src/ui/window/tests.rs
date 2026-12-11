use gpui::{TestAppContext, div};

use super::*;

/// A window with nothing but a composer.
struct Composer(Entity<TextareaState>);

impl Render for Composer {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        div()
    }
}

/// Round 2 UI N5: the window takes every text the store holds given
/// back for the shown haest into its composer, in the order sent, each
/// once: two replies that came back in the other order make one front.
#[gpui::test]
fn the_window_puts_every_text_given_back_into_its_composer(cx: &mut TestAppContext) {
    use crate::link::{Event, Found, Link, LinkError, Tag};

    cx.update(gpui_component::init);
    let store = cx.new(|_| {
        let mut store = Store::new(std::path::PathBuf::from("/x"), Link::detached());
        let found = Found {
            sid: "s1".into(),
            session: "a".into(),
            model: "p:m".into(),
            pid: 1,
            access: haest::wire::Access::Command,
            started_ms: 1,
        };
        store.apply(Event::Sessions(vec![found.clone()]));
        store.apply(Event::Attached {
            sid: "s1".into(),
            found,
        });
        store.select("s1");
        store
    });
    let open: OpenApprovals = std::rc::Rc::new(|_, _| {});
    let window = cx.add_window(|window, cx| MainWindow::new(store.clone(), open, window, cx));
    store.update(cx, |s, cx| {
        for sent in [2, 1] {
            let tag = Tag::Turn {
                sent,
                text: format!("typed {sent}"),
            };
            let why = "stopped".into();
            let (sid, result) = ("s1".into(), Err(LinkError::Unread { why }));
            s.apply(Event::Reply { sid, tag, result });
        }
        cx.notify();
    });
    cx.run_until_parked();
    let text = window
        .update(cx, |w, _, cx| w.composer.read(cx).value().to_string())
        .unwrap();
    assert_eq!(text, "typed 1\n\ntyped 2");
}

/// T57 B8, G1: texts the stop gave back in replies of their own go into
/// the composer in the order they were sent, whichever came back first,
/// in front of a draft in more than one byte a character, and what was
/// selected in the draft (its direction too) stays selected. Nothing is
/// sent: the composer holds them.
#[gpui::test]
fn texts_given_back_one_by_one_go_in_in_the_order_sent(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    for back in [[(1, "ett"), (2, "två")], [(2, "två"), (1, "ett")]] {
        let window =
            cx.add_window(|window, cx| Composer(cx.new(|cx| TextareaState::new(window, cx))));
        let (text, selected, reversed) = window
            .update(cx, |root, window, cx| {
                let mut given = GivenBack::default();
                root.0.update(cx, |c, cx| {
                    c.insert("héj då", window, cx);
                    // "j d", the caret at its start.
                    c.set_selected_range_with_direction(3..6, true, cx);
                    for (sent, text) in back {
                        put_back(c, &mut given, (sent, text), window, cx);
                    }
                    let text = c.value().to_string();
                    (text, c.selected_range(), c.is_selection_reversed())
                })
            })
            .unwrap();
        let front = "ett\n\ntvå\n\n";
        assert_eq!(text, format!("{front}héj då"), "{back:?}");
        assert_eq!(&text[selected.clone()], "j d", "{back:?}");
        assert_eq!(selected.start, front.len() + "hé".len(), "{back:?}");
        assert!(reversed, "{back:?}");
    }
}
