//! A stdio server's process, which haest owns as it owns a command's: it
//! leads a process group of its own, so neither the terminal's keys (the
//! Ctrl+C that stops a turn) nor a signal to haest reach it, and the group
//! is on haest-core's list of the children haest runs until it is reaped,
//! so a host's `end_children` ends it on its way out, stdin first.

use std::{
    borrow::Cow,
    io,
    pin::Pin,
    process::Stdio,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll},
    time::Duration,
};

use haest_core::__private::{Group, signal_group};
use rmcp::{
    RoleClient,
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
    transport::{Transport, async_rw::AsyncRwTransport},
};
use tokio::{
    io::AsyncWrite,
    process::{Child, ChildStdin, ChildStdout, Command},
};

/// How long a server has to end once its stdin closes, and again once it
/// got SIGTERM, before the next step: what rmcp's own child process
/// transport gave it.
const WAIT: Duration = Duration::from_secs(3);

/// A stdio server's process, and the MCP connection over its stdin and
/// stdout.
pub(crate) struct StdioServer {
    /// Dropped first: a server dropped unclosed has its group killed while
    /// tokio has not reaped it yet, so its pid is still its own.
    group: Group,
    child: Child,
    /// The pipe [`Stdin`] writes, which the close shuts itself.
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    io: AsyncRwTransport<RoleClient, ChildStdout, Stdin>,
}

impl StdioServer {
    /// `cmd` started with its stdin and stdout piped, stderr ignored, in a
    /// process group of its own, listed; killed if it is dropped unclosed.
    pub(crate) fn spawn(mut cmd: Command) -> io::Result<Self> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        let mut child = cmd.spawn()?;
        let pid = child.id().expect("not reaped: it has just started");
        let stdout = child.stdout.take().expect("piped");
        let stdin = Arc::new(Mutex::new(child.stdin.take()));
        let listed = Arc::clone(&stdin);
        let written = Stdin(Arc::clone(&stdin));
        Ok(Self {
            group: Group::enter_server(pid, move || close(&listed)),
            child,
            stdin,
            io: AsyncRwTransport::new_client(stdout, written),
        })
    }

    /// MCP's stdio shutdown, to the server's whole group: its stdin closes;
    /// if it runs on, SIGTERM; if it still runs, SIGKILL. Each step waits
    /// [`WAIT`] for it to end. Once reaped, it is off the list.
    async fn shut_down(&mut self) -> io::Result<()> {
        // The pipe itself, never through the connection's writer: a write
        // the server stopped reading holds that writer until rmcp drops its
        // sends, which it does only once this has returned.
        close(&self.stdin);
        for sig in [libc::SIGTERM, libc::SIGKILL] {
            if tokio::time::timeout(WAIT, self.child.wait()).await.is_ok() {
                break;
            }
            // tokio says its id until it has reaped it: the group is still
            // the server's.
            if let Some(pid) = self.child.id() {
                signal_group(pid, sig);
            }
        }
        let ended = self.child.wait().await;
        self.group.done();
        ended.map(drop)
    }
}

/// Over the connection's own transport, which closes only the stdin: its
/// close is MCP's whole stdio shutdown.
#[warn(clippy::missing_trait_methods)]
impl Transport<RoleClient> for StdioServer {
    type Error = io::Error;

    /// Its own name, as rmcp's default gives it: not the inner transport's.
    fn name() -> Cow<'static, str> {
        std::any::type_name::<Self>().into()
    }

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        self.io.send(item)
    }

    fn receive(&mut self) -> impl Future<Output = Option<RxJsonRpcMessage<RoleClient>>> + Send {
        self.io.receive()
    }

    fn close(&mut self) -> impl Future<Output = io::Result<()>> + Send {
        self.shut_down()
    }
}

/// The server's stdin as the connection writes it. The close and
/// `end_children` (from its own thread) shut the pipe without it: shared,
/// behind a lock, closed by whichever comes first.
struct Stdin(Arc<Mutex<Option<ChildStdin>>>);

impl AsyncWrite for Stdin {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match lock(&self.0).as_mut() {
            Some(pipe) => Pin::new(pipe).poll_write(cx, buf),
            None => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match lock(&self.0).as_mut() {
            Some(pipe) => Pin::new(pipe).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        close(&self.0);
        Poll::Ready(Ok(()))
    }
}

/// The pipe closed: the server reads to its end.
fn close(stdin: &Mutex<Option<ChildStdin>>) {
    lock(stdin).take();
}

/// Nothing panics while it is held (a pipe's poll does not), so a poisoned
/// one is whole.
fn lock(stdin: &Mutex<Option<ChildStdin>>) -> MutexGuard<'_, Option<ChildStdin>> {
    stdin.lock().unwrap_or_else(PoisonError::into_inner)
}
