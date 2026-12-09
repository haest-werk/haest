use std::{
    cell::Cell,
    sync::atomic::{AtomicU64, Ordering},
};

use super::take_the_terminal;

/// Round 4 U1: the human's stops are counted once the terminal is the
/// read's, right before it starts. A stop while the read waited for the
/// terminal (a Ctrl+C that answered an approval ask holding it) is counted
/// before the read, so the line typed next is sent; a stop once the read
/// runs is counted after it, and gives that line back. Counted before the
/// read waited, as `converse` did, the first gave the next line back.
#[tokio::test]
async fn the_stops_are_counted_once_the_terminal_is_the_reads() {
    let stdin = tokio::sync::Mutex::new(());
    let stops = AtomicU64::new(0);
    let counted = Cell::new(None);
    let ask = stdin.lock().await;
    let mut stop = std::pin::pin!(std::future::pending::<()>());
    let opens = || counted.set(Some(stops.load(Ordering::SeqCst)));
    let taken = take_the_terminal(&stdin, stop.as_mut(), true, opens);
    let mut taken = std::pin::pin!(taken);
    tokio::select! {
        biased;
        _ = &mut taken => panic!("the ask holds the terminal"),
        () = std::future::ready(()) => {}
    }
    // The Ctrl+C that answered the ask, then the ask lets go.
    stops.fetch_add(1, Ordering::SeqCst);
    drop(ask);
    let terminal = taken.await;
    assert!(terminal.is_some(), "the read opens");
    assert_eq!(counted.get(), Some(1), "the ask's stop is before the read");
    // A stop once the read runs moves the count past what it opened on.
    stops.fetch_add(1, Ordering::SeqCst);
    assert_ne!(counted.get(), Some(stops.load(Ordering::SeqCst)));
}

/// A read whose stop already ended, where it gives way, opens nothing:
/// nothing is counted.
#[tokio::test]
async fn no_read_opens_when_its_stop_already_ended() {
    let stdin = tokio::sync::Mutex::new(());
    let counted = Cell::new(false);
    let mut stop = std::pin::pin!(std::future::ready(()));
    let taken = take_the_terminal(&stdin, stop.as_mut(), true, || counted.set(true)).await;
    assert!(taken.is_none());
    assert!(!counted.get());
}
