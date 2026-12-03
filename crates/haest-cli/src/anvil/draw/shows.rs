//! What the blocks that only show draw in their frame, as text a human
//! reads: a note's markdown, a card's or board's tasks with the progress
//! counted from them (§4.12.1), a chart's numbers, a flow's steps and
//! arrows, a message with its envelope and its state (a draft unless an
//! attribute says otherwise, §4.15.1). Nothing a block holds is parsed and
//! then left undrawn.

use anvil_md::{Attr, Block, Kind, TaskState};

use super::{DIM, Frame, PROMPT, Row, WARN};
use crate::markdown::{self, Color, Span, Style, anvil_fences, one_line};

/// A note that says something is dangerous.
const DANGER: Style = Style::fg(Color::Red);

/// `block`'s content into `frame`; what its head says.
pub(super) fn body(frame: &mut Frame, block: &Block) -> Vec<Span> {
    let head = match block.kind {
        Kind::Card | Kind::Board => tasks(frame, block),
        Kind::Chart => chart(frame, block),
        Kind::Flow => flow(frame, block),
        Kind::Message => return message(frame, block),
        Kind::Note => return note(frame, block),
        kind => kind.as_str().to_owned(),
    };
    prose(frame, &block.prose);
    vec![Span::styled(head, DIM)]
}

/// The block's prompt and subtext, first.
fn top(frame: &mut Frame, block: &Block) {
    frame.text(&block.prompt, PROMPT);
    frame.text(&block.subtext, DIM);
}

fn attr<'b>(block: &'b Block, key: &str) -> Option<&'b str> {
    block.attrs.get(key).and_then(Attr::as_str)
}

/// A body of markdown, drawn as markdown. One that holds an ANVIL fence is
/// drawn as its text, so a fence inside a fence is never drawn again (the
/// spec's depth guard, §4.5).
fn prose(frame: &mut Frame, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if anvil_fences(text).is_empty() {
        frame.nest(markdown::lines(text, frame.room));
    } else {
        text.lines()
            .for_each(|line| frame.text(line, Style::default()));
    }
}

fn note(frame: &mut Frame, block: &Block) -> Vec<Span> {
    top(frame, block);
    prose(frame, &block.prose);
    let head = match attr(block, "tone") {
        Some("warn") => Span::styled("warning", WARN),
        Some("danger") => Span::styled("danger", DANGER),
        _ => Span::styled("note", DIM),
    };
    vec![head]
}

fn tasks(frame: &mut Frame, block: &Block) -> String {
    top(frame, block);
    for chips in &block.meta {
        frame.text(&chips.join(" · "), DIM);
    }
    let rows = block.tasks.iter().map(|task| {
        let state = match task.state {
            TaskState::Todo => "[ ] ",
            TaskState::Flight => "[~] ",
            TaskState::Done => "[x] ",
            TaskState::Blocked => "[!] ",
            _ => "[?] ",
        };
        let rollup = task.rollup.map(|r| format!("{}/{}", r.done, r.total));
        let rest = [one_line(&task.meta), rollup.unwrap_or_default()];
        Row::new(
            Span::plain(state),
            Span::plain(one_line(&task.label)),
            rest.map(|cell| Span::styled(cell, DIM)),
        )
    });
    frame.rows(rows.collect());
    // A task's detail, under the tasks: a row stays one line where it fits.
    for task in block.tasks.iter().filter(|t| !t.detail.trim().is_empty()) {
        let detail = format!("{}: {}", one_line(&task.label), one_line(&task.detail));
        frame.text(&detail, DIM);
    }
    let progress = block.progress();
    let (done, total) = (progress.done, progress.total);
    format!("{} · {done} of {total} done", block.kind.as_str())
}

fn chart(frame: &mut Frame, block: &Block) -> String {
    top(frame, block);
    if block.data.iter().all(|d| d.label.is_empty()) {
        let values: Vec<&str> = block.data.iter().map(|d| d.raw.as_str()).collect();
        frame.text(&values.join(", "), Style::default());
    } else {
        let rows = block.data.iter().map(|d| {
            let was = d.was.as_ref().map(|w| format!("was {}", w.raw));
            let rest = [
                Span::plain(one_line(&d.raw)),
                Span::styled(one_line(&d.note), DIM),
                Span::styled(one_line(&was.unwrap_or_default()), DIM),
            ];
            Row::new(Span::plain(""), Span::plain(one_line(&d.label)), rest)
        });
        frame.rows(rows.collect());
    }
    match attr(block, "unit") {
        Some(unit) => format!("chart · {}", one_line(unit)),
        None => "chart".to_owned(),
    }
}

fn flow(frame: &mut Frame, block: &Block) -> String {
    top(frame, block);
    let label = |id: &str| {
        let node = block.nodes.iter().find(|n| n.id == id);
        one_line(node.map_or(id, |n| n.label.as_str()))
    };
    for edge in &block.edges {
        let arrow = if edge.undirected { " -- " } else { " → " };
        let step = format!("{}{arrow}{}", label(&edge.from), label(&edge.to));
        let spans = [
            Span::plain(step),
            Span::plain(" "),
            Span::styled(one_line(&edge.label), DIM),
        ];
        frame.wrapped(&spans);
    }
    // A node no edge names is still drawn: the flow never drops a row.
    let alone = block
        .nodes
        .iter()
        .filter(|n| !block.edges.iter().any(|e| e.from == n.id || e.to == n.id));
    for node in alone {
        let spans = [
            Span::plain(one_line(&node.label)),
            Span::plain(" "),
            Span::styled(one_line(&node.note), DIM),
        ];
        frame.wrapped(&spans);
    }
    "flow".to_owned()
}

/// A message an agent proposes to send: its subject, its envelope, its
/// body and attachments, and its state on the frame's head, a draft that
/// was not sent unless an attribute says so. Its `ask=` is shown; the
/// terminal never answers it.
fn message(frame: &mut Frame, block: &Block) -> Vec<Span> {
    let subject = Some(block.prompt.as_str()).filter(|p| !p.trim().is_empty());
    frame.text(subject.or(attr(block, "subject")).unwrap_or(""), PROMPT);
    let envelope = ["from", "to", "cc", "bcc"].into_iter().filter_map(|key| {
        let value = attr(block, key)?;
        Some(Row::new(
            Span::plain(""),
            Span::styled(key, DIM),
            [Span::plain(one_line(value))],
        ))
    });
    frame.rows(envelope.collect());
    prose(frame, &block.prose);
    for attachment in &block.meta {
        frame.text(&format!("+ {}", attachment.join(" · ")), DIM);
    }
    if let Some(ask) = attr(block, "ask") {
        frame.text(&format!("› {ask}"), DIM);
    }
    let state = match attr(block, "state") {
        Some(state) => one_line(state),
        None if block.attrs.get("sent").is_some() => "sent".to_owned(),
        None if block.attrs.get("error").is_some() => "failed".to_owned(),
        None => "draft · not sent".to_owned(),
    };
    let channel = attr(block, "channel").map(one_line);
    let head = [Some("message".to_owned()), channel, Some(state)];
    vec![Span::styled(
        head.into_iter().flatten().collect::<Vec<_>>().join(" · "),
        DIM,
    )]
}
