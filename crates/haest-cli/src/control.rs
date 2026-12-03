//! The control socket a run opens when `control_socket` says so: another
//! program here reaches the conversation through it (`haest ctl`).

use std::path::PathBuf;

use haest::{
    config::ControlSocket,
    core::error::report,
    runtime::Ui,
    transport::{Attached, Grant, UnixSocket},
    wire::Origin,
};

use crate::{run::Session, short, term::TermUi};

/// The control socket, when the setting opens one, its input another
/// program's. Detached when the returned value drops. One that cannot open
/// is said, and the run goes on without it.
pub(crate) fn control_socket(
    session: &Session,
    (open, dir): (ControlSocket, PathBuf),
    ui: &TermUi,
) -> Option<Attached> {
    let grant = match open {
        ControlSocket::Off => return None,
        ControlSocket::Command => Grant::command(Origin::Agent),
        // Watch, and a level this command does not know yet: the least access.
        _ => Grant::watch(Origin::Agent),
    };
    let sid = &session.meta().sid;
    match UnixSocket::new(&dir).attach(session.clone(), grant) {
        Ok(attached) => {
            let id = short(sid);
            ui.info(&format!(
                "Control socket open ({open}): haest ctl events {id} --follow"
            ));
            Some(attached)
        }
        Err(e) => {
            ui.warn(&format!("No control socket: {}", report(&e)));
            None
        }
    }
}
