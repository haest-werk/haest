//! A child process a test started, killed and reaped however the test ends
//! (an assertion that fails, a timeout, a panic), so a failing test leaves
//! no process behind.

use std::{
    ops::{Deref, DerefMut},
    process::Child,
};

pub(crate) struct Reaped(pub(crate) Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        // One that already exited is only reaped.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Deref for Reaped {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Reaped {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}
