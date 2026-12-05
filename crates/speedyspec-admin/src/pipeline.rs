//! The write pipeline: the steps an admin write runs, in order, around its handler.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, ScreenScope};

use crate::error_reply;

/// What a write route declares, from the reference: the hooks it fires and the environments it needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteSteps {
    /// The hooks the write fires, `sanitize_option_*` names included.
    pub hooks: Vec<String>,
    /// Enter the classic admin environment (menu, `admin_init`) first.
    pub classic: bool,
    /// Fill the legacy globals (`$_POST` and friends) from the call.
    pub legacy: bool,
}

/// A guard that restores what it changed when dropped (Memento).
pub trait Restore {}

/// The replaceable steps of a write (the Template Method's hooks).
pub trait WriteStage {
    /// Whether the caller may do this write.
    fn authorize(&self, call: &AdminCall) -> Result<(), AdminError>;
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

/// Authorize, classic environment, legacy bridge, handle, screen hooks; guards restore in reverse order.
pub struct WritePipeline<'a> {
    pub steps: &'a WriteSteps,
    /// Whether any callback is registered on the named hook. For a settings save the caller answers `true` for a
    /// declared hook and for any `sanitize_option_{option}` of the page's group: those callbacks read `$_POST`.
    pub has_callbacks: &'a dyn Fn(&str) -> bool,
}

impl WritePipeline<'_> {
    /// Runs `stage` for `call`; errors answer as WordPress's REST server does.
    pub fn run(&self, stage: &dyn WriteStage, call: &AdminCall) -> AdminReply {
        self.attempt(stage, call).unwrap_or_else(error_reply)
    }

    fn attempt(&self, stage: &dyn WriteStage, call: &AdminCall) -> Result<AdminReply, AdminError> {
        stage.authorize(call)?;
        // The fast path: no callback can observe the environment, so none is built.
        if !self
            .steps
            .hooks
            .iter()
            .any(|hook| (self.has_callbacks)(hook))
        {
            return stage.handle(call);
        }
        // Locals drop in reverse order of declaration on every path, panics included.
        let _classic = if self.steps.classic {
            stage.enter_classic(call)?
        } else {
            None
        };
        let _legacy = if self.steps.legacy {
            stage.fill_legacy(call)?
        } else {
            None
        };
        let mut reply = stage.handle(call)?;
        stage.screen_hooks(call, &mut reply)?;
        Ok(reply)
    }
}
