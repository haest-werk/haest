//! Real files, processes and sockets.

use std::{fs, os::unix::fs::PermissionsExt, path::Path};

use tokio::{io::AsyncWriteExt, net::UnixStream};

use super::*;
use crate::{Files, Watch};

/// Listens to `watch`, and keeps what it hears: a line each.
fn hear(
    watch: Watch,
) -> (
    tokio::task::JoinHandle<io::Result<()>>,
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
    // One that names a directory, one that is absolute.
    let old = dir.join("old/**").display().to_string();
    let watch = files(dir, &["**/*.rs"], &["gen", &old]);
    let (task, heard) = hear(Watch::Files(watch));
    on(dir, &heard).await;

    put(dir, "src/deep/new.rs", "1");
    // An editor saves by putting another file in the place of the old one.
    put(dir, "src/old.rs.tmp", "2");
    fs::rename(dir.join("src/old.rs.tmp"), dir.join("src/old.rs")).unwrap();
    fs::remove_file(dir.join("src/gone.rs")).unwrap();
    for other in [
        "src/x.txt",
        "gen/a.rs",
        "old/b/a.rs",
        "target/a.rs",
        "sub/.git/a.rs",
    ] {
        put(dir, other, "1");
    }
    until("the burst", || !held(&heard).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(
        *held(&heard),
        ["created src/deep/new.rs, deleted src/gone.rs, modified src/old.rs"]
    );
    assert!(!task.is_finished());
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

    // Written under its other name, elsewhere: the system tells of that one.
    let other = tempfile::tempdir().unwrap();
    fs::hard_link(dir.join("on.rs"), other.path().join("on.rs")).unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    held(&heard).clear();
    put(other.path(), "on.rs", "written elsewhere");
    until("the silent one", || {
        held(&heard).contains(&"modified on.rs".to_string())
    })
    .await;
}

/// A link to a directory is where it leads now.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_leads_elsewhere_is_followed_there() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let lead = |to: &str| {
        let _ = fs::remove_file(dir.join("now"));
        std::os::unix::fs::symlink(dir.join(to), dir.join("now")).unwrap();
    };
    let (task, heard) = hear(Watch::Files(files(dir, &["now/*.log", "on.rs"], &[])));
    on(dir, &heard).await;
    let said = async |what: &str| {
        until(what, || held(&heard).join(", ").contains(what)).await;
        held(&heard).clear();
    };
    put(dir, "one/a.log", "1");
    lead("one");
    said("created one/a.log").await;
    put(dir, "two/b.log", "1");
    lead("two");
    said("deleted one/a.log, created two/b.log").await;
    put(dir, "two/b.log", "22");
    said("modified two/b.log").await;
    assert!(!task.is_finished());
}

/// A pattern that can match no file is said, not listened to in silence.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_is_no_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    put(dir, "src/a.rs", "1");
    for named in ["src", "src/"] {
        let (task, _) = hear(Watch::Files(files(dir, &[named], &["src/gen"])));
        let end = tokio::time::timeout(Duration::from_secs(5), task).await;
        let error = end.unwrap().unwrap().unwrap_err().to_string();
        assert!(error.contains("`src/**`"), "{error}");
    }
    let every = Some(Duration::ZERO);
    let watch = Files {
        every,
        ..files(dir, &["on.rs"], &[])
    };
    let (_task, heard) = hear(Watch::Files(watch));
    on(dir, &heard).await;
}

/// Nothing in it is lost: neither what is made with it, nor what is in
/// another one of its name.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_may_come_and_go_and_come_again() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (task, heard) = hear(Watch::Files(files(dir, &["out/**"], &[])));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let said = async |what: &str| {
        let all = || held(&heard).join(", ");
        for _ in 0..100 {
            if all().ends_with(what) {
                return held(&heard).clear();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("not {what}: {}", all());
    };
    put(dir, "out/a", "1");
    said("created out/a").await;
    fs::remove_dir_all(dir.join("out")).unwrap();
    put(dir, "out/b", "1");
    said("deleted out/a, created out/b").await;
    put(dir, "out/b", "22");
    said("modified out/b").await;
    assert!(!task.is_finished());
}

/// A build that writes without end where nobody looks puts off no event.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_left_out_does_not_hold_up_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (_task, heard) = hear(Watch::Files(files(dir, &["**/*.rs"], &["gen"])));
    on(dir, &heard).await;
    let started = std::time::Instant::now();
    put(dir, "a.rs", "1");
    while held(&heard).is_empty() {
        for noise in ["target/x.rs", "gen/x.rs", "log.txt"] {
            put(dir, noise, &format!("{:?}", started.elapsed()));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(started.elapsed() < Duration::from_secs(6), "held up");
    }
    assert_eq!(*held(&heard), ["created a.rs"]);
}

/// What cannot be read is not gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_that_cannot_be_read_keeps_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    put(dir, "in/a", "1");
    let watch = Files {
        every: Some(Duration::from_millis(50)),
        ..files(dir, &["**"], &[])
    };
    let (_task, heard) = hear(Watch::Files(watch));
    on(dir, &heard).await;
    let mode = |mode| fs::set_permissions(dir.join("in"), fs::Permissions::from_mode(mode));
    mode(0o000).unwrap();
    let hidden = fs::read_dir(dir.join("in")).is_err();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    mode(0o755).unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // Root reads all the same.
    assert!(!hidden || held(&heard).is_empty(), "{:?}", held(&heard));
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
    end.unwrap().unwrap().unwrap();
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
    // The next one waits for it to let go: a rule that is replaced.
    let next = hear(socket());
    task.abort();
    let answers = || std::os::unix::net::UnixStream::connect(&path).is_ok();
    until("the old one is gone", || task.is_finished()).await;
    until("the next one", answers).await;
    // Removed by somebody, it is an error, so that it is made again.
    fs::remove_file(&path).unwrap();
    let end = tokio::time::timeout(Duration::from_secs(10), next.0).await;
    let error = end.unwrap().unwrap().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");

    // One of another kind is not ours to judge.
    let other = std::os::unix::net::UnixDatagram::bind(&path).unwrap();
    assert!(hear(socket()).0.await.unwrap().is_err());
    assert!(path.exists());
    drop(other);
    fs::remove_file(&path).unwrap();

    // One left behind by a program that was killed is replaced; a file is not.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let (task, heard) = hear(socket());
    until("a socket that answers", answers).await;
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

/// What it deletes is its doing too, though nothing is left to say when.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_deletes_what_it_watches_runs_once() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "out/deep/a.txt", "a");
    let yaml = format!(
        "name: clean\non:\n  file: {{ paths: '{0}/**' }}\nsteps:\n  - run: rm -rf {0}/out\n",
        dir.path().display()
    );
    let (runner, _told) = runner(&[&yaml]);
    tokio::time::sleep(Duration::from_millis(700)).await;
    put(dir.path(), "go", "1");
    until("it ran", || !dir.path().join("out").exists()).await;
    let log = || format!("{:?}", runner.log("clean"));
    until("its own work is heard", || log().contains("Cycle")).await;
    assert_eq!(runner.status("clean").unwrap().runs, 1, "{}", log());
}
