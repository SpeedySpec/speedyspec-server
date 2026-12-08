//! The write pipeline: the steps an admin write runs, in order, around its handler: authorize, legacy bridge,
//! classic environment, handle, screen hooks. The bridge comes first so `admin_init` callbacks (which may call
//! `register_setting()`) see `$_POST`.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, ScreenScope};

use crate::error_reply;

/// What a write route declares, from the reference: the hooks it fires and the environments it needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteSteps {
    /// The hooks the write fires. The fast path asks `has_callbacks` about these names and the stage's
    /// [`WriteStage::authorized_hooks`] only, so a settings save must list `sanitize_option_{option}` for every option
    /// of its group in one or the other: one left out cannot keep the bridge on.
    pub hooks: Vec<String>,
    /// Enter the classic admin environment (menu, `admin_init`) first.
    pub classic: bool,
    /// Fill the legacy globals (`$_POST` and friends) from the call.
    pub legacy: bool,
}

/// A guard that restores what it changed when dropped (Memento): implementors restore in `Drop`.
pub trait Restore {}

/// The replaceable steps of a write (the Template Method's hooks).
pub trait WriteStage {
    /// Whether the caller may do this write.
    fn authorize(&self, call: &AdminCall) -> Result<(), AdminError>;
    /// Hooks the stage learned while authorizing, asked about with [`WriteSteps::hooks`] for the fast path: a settings
    /// save reads its group's options (and so each `sanitize_option_{option}`) only once the caller may save, so no
    /// plugin filter runs before the capability check. None by default.
    fn authorized_hooks(&self) -> Vec<String> {
        Vec::new()
    }
    /// Loads the classic environment; `Ok(None)` when it enters no screen (a settings save loads only the menu and
    /// `admin_init`).
    fn enter_classic(&self, call: &AdminCall) -> Result<Option<Box<dyn ScreenScope>>, AdminError>;
    /// The legacy bridge: the call as `$_POST`, until the guard drops.
    fn fill_legacy(&self, call: &AdminCall) -> Result<Option<Box<dyn Restore>>, AdminError>;
    /// The write itself.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError>;
    /// The hooks that run after the write, and what they add to `reply`.
    fn screen_hooks(&self, call: &AdminCall, reply: &mut AdminReply) -> Result<(), AdminError>;
}

/// Authorize, legacy bridge, classic environment, handle, screen hooks; guards restore in reverse order (classic
/// first, then the bridge).
pub struct WritePipeline<'a> {
    pub steps: &'a WriteSteps,
    /// Whether any callback is registered on the named hook; asked only for names in `steps.hooks` and the stage's
    /// `authorized_hooks()`. A settings save lists `admin_init` and every `sanitize_option_{option}` of the page's
    /// group there (the callbacks read `$_POST`).
    pub has_callbacks: &'a dyn Fn(&str) -> bool,
}

impl WritePipeline<'_> {
    /// Runs `stage` for `call`: authorize, then (unless the fast path applies) the bridge and the classic
    /// environment, handle, screen hooks. Errors answer as WordPress's REST server does.
    pub fn run(&self, stage: &dyn WriteStage, call: &AdminCall) -> AdminReply {
        self.attempt(stage, call).unwrap_or_else(error_reply)
    }

    fn attempt(&self, stage: &dyn WriteStage, call: &AdminCall) -> Result<AdminReply, AdminError> {
        stage.authorize(call)?;
        // The fast path: no callback can observe the environment, so none is built.
        let learned = stage.authorized_hooks();
        if !self
            .steps
            .hooks
            .iter()
            .chain(&learned)
            .any(|hook| (self.has_callbacks)(hook))
        {
            return stage.handle(call);
        }
        // Locals drop in reverse order of declaration on every path, panics included: classic, then the bridge.
        let _legacy = if self.steps.legacy {
            stage.fill_legacy(call)?
        } else {
            None
        };
        let _classic = if self.steps.classic {
            stage.enter_classic(call)?
        } else {
            None
        };
        let mut reply = stage.handle(call)?;
        stage.screen_hooks(call, &mut reply)?;
        Ok(reply)
    }
}
