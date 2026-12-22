//! Real files, processes and sockets.

use std::{fs, os::unix::fs::PermissionsExt, path::Path};

use tokio::{io::AsyncWriteExt, net::UnixStream};

use super::*;
use crate::{Files, Watch};

/// Listens to `watch`, and keeps what it hears: a line each.
fn hear(
    watch: Watch,
) -> (
    tokio::task::JoinHandle<io::Result<i32>>,
    Arc<Mutex<Vec<String>>>,
) {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let (lines, changes) = (heard.clone(), heard.clone());
    let news = News::new(
        Lines::new(move |line| held(&lines).push(line.to_string())),
        move |all| {
            let all: Vec<_> = (all.iter())
                .map(|change| format!("{} {}", change.kind.as_str(), change.path))
                .collect();
            held(&changes).push(all.join(", "));
        },
    );
    (tokio::spawn(run_watch(watch, news)), heard)
}

fn files(dir: &Path, paths: &[&str], ignore: &[&str]) -> Files {
    let all = |patterns: &[&str]| patterns.iter().map(ToString::to_string).collect();
    Files {
        dir: dir.to_path_buf(),
        paths: all(paths),
        ignore: all(ignore),
        every: None,
    }
}

/// Write a file now and then until one is heard of: the watch is on then.
async fn on(dir: &Path, heard: &Mutex<Vec<String>>) {
    for n in 0..10 {
        fs::write(dir.join("on.rs"), format!("{n}")).unwrap();
        tokio::time::sleep(Duration::from_millis(1000)).await;
        if !std::mem::take(&mut *held(heard)).is_empty() {
            return;
        }
    }
    panic!("the watch never came on");
}

fn put(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_heard_as_one_event_a_burst() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    put(dir, "src/old.rs", "1");
    put(dir, "src/gone.rs", "1");
    let watch = files(dir, &["**/*.rs"], &["gen/**"]);
    let (task, heard) = hear(Watch::Files(watch));
    on(dir, &heard).await;

    put(dir, "src/deep/new.rs", "1");
    // An editor saves by putting another file in the place of the old one.
    put(dir, "src/old.rs.tmp", "2");
    fs::rename(dir.join("src/old.rs.tmp"), dir.join("src/old.rs")).unwrap();
    fs::remove_file(dir.join("src/gone.rs")).unwrap();
    for other in ["src/x.txt", "gen/a.rs", "target/a.rs", "sub/.git/a.rs"] {
        put(dir, other, "1");
    }
    until("the burst", || !held(&heard).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(
        *held(&heard),
        ["created src/deep/new.rs, deleted src/gone.rs, modified src/old.rs"]
    );
    assert!(!task.is_finished());

    fs::remove_dir_all(dir).unwrap();
    let end = tokio::time::timeout(Duration::from_secs(10), task).await;
    let error = end.unwrap().unwrap().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disk_that_tells_nothing_is_looked_at() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    put(dir, "target/debug/x", "1");
    let watch = Files {
        every: Some(Duration::from_millis(50)),
        ..files(dir, &["target/debug/x", "on.rs"], &[])
    };
    let (_task, heard) = hear(Watch::Files(watch));
    on(dir, &heard).await;
    put(dir, "target/debug/x", "22");
    until("the named one", || {
        held(&heard).contains(&"modified target/debug/x".to_string())
    })
    .await;
}

#[tokio::test]
async fn a_directory_that_is_not_there_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let watch = files(dir.path(), &["nope/*.rs"], &[]);
    let error = hear(Watch::Files(watch)).0.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("nope"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_is_watched_to_its_end() {
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let (task, _) = hear(Watch::Process { pid: child.id() });
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!task.is_finished());
    child.kill().unwrap();
    child.wait().unwrap();
    let end = tokio::time::timeout(Duration::from_secs(5), task).await;
    assert_eq!(end.unwrap().unwrap().unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_is_this_user_s_and_hands_on_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.sock");
    let socket = || Watch::Socket {
        path: "x.sock".into(),
    };
    let socket = || socket().within(dir.path());
    let (task, heard) = hear(socket());
    until("the socket", || path.exists()).await;
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let mut one = UnixStream::connect(&path).await.unwrap();
    let mut other = UnixStream::connect(&path).await.unwrap();
    one.write_all(b"half").await.unwrap();
    other.write_all(b"whole\n").await.unwrap();
    until("the whole one", || held(&heard).len() == 1).await;
    one.write_all(b" and half\n").await.unwrap();
    until("both", || *held(&heard) == ["whole", "half and half"]).await;

    let error = hear(socket()).0.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AddrInUse, "{error}");
    task.abort();
    until("it is removed", || !path.exists()).await;

    // One left behind by a program that was killed is replaced; a file is not.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let (task, heard) = hear(socket());
    until("a socket that answers", || {
        std::os::unix::net::UnixStream::connect(&path).is_ok()
    })
    .await;
    assert!(held(&heard).is_empty());
    task.abort();
    until("it is removed", || !path.exists()).await;
    fs::write(&path, "mine").unwrap();
    assert!(hear(socket()).0.await.unwrap().is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
}

/// A whole rule: it formats a file when it is saved, and its own write does
/// not wake it.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_writes_what_it_watches_runs_once_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    fs::write(&file, "a").unwrap();
    let yaml = format!(
        "name: fmt\non:\n  file: {{ paths: '{0}/*.txt' }}\nsteps:\n  - run: sleep 0.2; echo done >> {0}/a.txt; sleep 0.2\n",
        dir.path().display()
    );
    let (runner, _told) = runner(&[&yaml]);
    tokio::time::sleep(Duration::from_millis(700)).await;
    fs::write(&file, "b\n").unwrap();
    until("it ran", || runner.status("fmt").unwrap().runs == 1).await;
    let log = || format!("{:?}", runner.log("fmt"));
    until("its own write is heard", || log().contains("Cycle")).await;
    assert_eq!(runner.status("fmt").unwrap().runs, 1, "{}", log());
    assert_eq!(fs::read_to_string(&file).unwrap(), "b\ndone\n");
    fs::write(&file, "c\n").unwrap();
    until("the next save", || runner.status("fmt").unwrap().runs == 2).await;
}
