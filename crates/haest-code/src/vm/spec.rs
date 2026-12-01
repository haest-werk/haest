//! [`VmSpec`]: what one run's guest gets, and the host functions it calls.

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::Arc,
    time::Duration,
};

use futures::{FutureExt, future::BoxFuture};
use haest_core::error::BoxError;
use serde_json::{Map, Value};

#[cfg(doc)]
use super::VmRun;
use super::{VmCaps, VmStop};

/// What a native function answers: `Ok` resolves the guest's promise with the
/// text, `Err` rejects it with an `Error` whose message is the error's text.
pub(crate) type NativeFuture = BoxFuture<'static, Result<String, BoxError>>;
/// A guest function haest answers later: a promise in the guest, its args as
/// strings (each one `String(arg)`; pass objects as JSON text).
pub(crate) type NativeFn = Arc<dyn Fn(Vec<String>) -> NativeFuture + Send + Sync>;

/// Asked when a run ends with native functions still answering (it was
/// stopped, or its engine failed): told what stopped it, it says how long
/// they have to end before they are dropped. It is asked again each time
/// one of them ends: once it says zero, the rest are dropped.
pub(crate) type CutFn = Arc<dyn Fn(Option<VmStop>) -> Duration + Send + Sync>;

/// A guest function answered at once, on the engine's thread: its args as
/// strings, `Ok` its return value, `Err` an `Error` thrown in the guest. It
/// must not block: the engine waits on it.
#[derive(Clone)]
pub(crate) struct SyncFn(
    pub(crate) Arc<dyn Fn(Vec<String>) -> Result<String, String> + Send + Sync>,
);

impl fmt::Debug for SyncFn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SyncFn")
    }
}

/// What one run's guest gets, and nothing more, and its bounds.
///
/// [`VmSpec::new`] (and `Default`) is a bare run in function mode: `console`,
/// no globals, no host functions, the default [`VmCaps`]. The `with_*`
/// setters add each part.
#[derive(Clone, Default)]
pub struct VmSpec {
    /// The run's bounds: time, memory, output.
    pub(crate) caps: VmCaps,
    /// Runs before the code, after the base prelude (console, `__settle`): builds the guest API.
    pub(crate) prelude: String,
    /// JSON globals, set before the prelude.
    pub(crate) values: Map<String, Value>,
    /// Global functions answered here, later, by name: a promise in the
    /// guest; an `Err` is an Error it can catch.
    pub(crate) native_fns: BTreeMap<String, NativeFn>,
    /// Global functions answered at once, on the engine's thread.
    pub(crate) sync_fns: BTreeMap<String, SyncFn>,
    /// None: function mode. Some: module mode, with the modules it may import.
    pub(crate) modules: Option<HashMap<String, String>>,
    /// Shown in stacks and error lines; default `code.js`.
    pub(crate) filename: Option<String>,
    /// What a run cut off with native functions still answering does about
    /// them; None drops them at once.
    pub(crate) on_cut: Option<CutFn>,
}

impl VmSpec {
    /// A bare run in function mode: the code is the body of an async
    /// function, and its `return` value is [`VmRun::value`].
    pub fn new() -> Self {
        Self::default()
    }

    /// The run's bounds (the default is [`VmCaps::default`]): past
    /// [`VmCaps::timeout`] it is stopped (wall clock, from when the
    /// engine starts, waiting on native functions included), memory past
    /// [`VmCaps::memory_bytes`] is an error inside the guest, and console
    /// output past [`VmCaps::max_log_chars`] is dropped.
    #[must_use]
    pub fn with_caps(mut self, caps: VmCaps) -> Self {
        self.caps = caps;
        self
    }

    /// The run's bounds.
    pub fn caps(&self) -> VmCaps {
        self.caps
    }

    /// JavaScript that runs before the code, after the base prelude
    /// (`console`): where a host builds the guest's API.
    #[must_use]
    pub fn with_prelude(mut self, prelude: impl Into<String>) -> Self {
        self.prelude = prelude.into();
        self
    }

    /// The global `name`, set to `value` before the prelude runs.
    #[must_use]
    pub fn with_value(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.values.insert(name.into(), value.into());
        self
    }

    /// The global function `name`, answered here, later: a promise in the
    /// guest. `f` gets the call's args as strings (each one `String(arg)`;
    /// pass objects as JSON text). Its `Ok` resolves the promise with the
    /// text; its `Err` rejects it with an `Error` whose message is the
    /// error's text (a `String` turns into one with `.into()`), which the
    /// guest can catch. A second function of the same name replaces the first.
    #[must_use]
    pub fn with_native_fn<F, Fut>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<String, BoxError>> + Send + 'static,
    {
        let f: NativeFn = Arc::new(move |args| f(args).boxed());
        self.native_fns.insert(name.into(), f);
        self
    }

    /// The global function `name`, answered at once on the engine's thread
    /// (no promise): `f` gets the call's args as strings and must not block.
    /// Its `Ok` is the return value; its `Err` is thrown as an `Error`.
    #[must_use]
    pub(crate) fn with_sync_fn(
        mut self,
        name: impl Into<String>,
        f: impl Fn(Vec<String>) -> Result<String, String> + Send + Sync + 'static,
    ) -> Self {
        self.sync_fns.insert(name.into(), SyncFn(Arc::new(f)));
        self
    }

    /// A run that ends with native functions still answering (it was
    /// stopped, or its engine failed) calls `f` with what stopped it, then
    /// gives them the time `f` returns to end before it drops them; their
    /// answers reach no guest. Without one they are dropped at once.
    #[must_use]
    pub(crate) fn with_on_cut(
        mut self,
        f: impl Fn(Option<VmStop>) -> Duration + Send + Sync + 'static,
    ) -> Self {
        self.on_cut = Some(Arc::new(f));
        self
    }

    /// Module mode: the code is an ES module, and `modules` are the ones it
    /// may import (exact name -> source). A module-mode run has no value.
    #[must_use]
    pub fn with_modules(
        mut self,
        modules: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>,
    ) -> Self {
        let modules = modules.into_iter().map(|(n, s)| (n.into(), s.into()));
        self.modules = Some(modules.collect());
        self
    }

    /// The name stacks and error lines show, in place of `code.js`.
    #[must_use]
    pub fn with_filename(mut self, filename: impl Into<String>) -> Self {
        self.filename = Some(filename.into());
        self
    }
}

/// The parts by name only: a native function has nothing to show.
impl fmt::Debug for VmSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VmSpec")
            .field("caps", &self.caps)
            .field("values", &self.values.keys().collect::<Vec<_>>())
            .field("native_fns", &self.native_fns.keys().collect::<Vec<_>>())
            .field("sync_fns", &self.sync_fns.keys().collect::<Vec<_>>())
            .field(
                "modules",
                &self.modules.as_ref().map(|m| m.keys().collect::<Vec<_>>()),
            )
            .field("filename", &self.filename)
            .finish_non_exhaustive()
    }
}
