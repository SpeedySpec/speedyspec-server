//! The write pipeline: authorize, classic environment, legacy bridge, handle, screen hooks; guards restore in
//! reverse order on every path; a callback-free operation takes the fast path.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{Restore, WritePipeline, WriteStage, WriteSteps};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, CapturedAssets, CapturedOutput, Interrupted, RouteName,
    ScreenScope,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

type Log = Rc<RefCell<Vec<String>>>;

struct Guard {
    name: &'static str,
    log: Log,
    drops: Rc<Cell<u32>>,
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
        self.log.borrow_mut().push(format!("drop {}", self.name));
    }
}
impl Restore for Guard {}
impl ScreenScope for Guard {
    fn set_screen(&self) -> Result<(), AdminError> {
        Ok(())
    }
    fn do_action(&self, _: &str, _: &[Value]) -> Result<String, Interrupted> {
        Ok(String::new())
    }
    fn capture_action(&self, _: &str, _: &[Value], _: &[&str]) -> Vec<CapturedOutput> {
        Vec::new()
    }
    fn capture_action_stopping(
        &self,
        _: &str,
        _: &[Value],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        (Vec::new(), None)
    }
    fn capture_assets(&self, run: &mut dyn FnMut()) -> CapturedAssets {
        run();
        CapturedAssets {
            scripts: Vec::new(),
            styles: Vec::new(),
            ajaxurl: String::new(),
        }
    }
    fn call_page(&self, _: &str) -> Result<String, Interrupted> {
        Ok(String::new())
    }
    fn exited(&self) -> bool {
        false
    }
}

#[derive(Default)]
struct Recorder {
    log: Log,
    drops: Rc<Cell<u32>>,
    deny: bool,
    fail_handle: Option<AdminError>,
    fail_classic: bool,
    fail_hooks: bool,
    panic_handle: bool,
    /// Hooks learned while authorizing.
    learned: Vec<String>,
}
impl Recorder {
    fn note(&self, what: &str) {
        self.log.borrow_mut().push(what.to_owned());
    }
    fn guard(&self, name: &'static str) -> Guard {
        Guard {
            name,
            log: self.log.clone(),
            drops: self.drops.clone(),
        }
    }
}
impl WriteStage for Recorder {
    fn authorize(&self, _: &AdminCall) -> Result<(), AdminError> {
        self.note("authorize");
        if self.deny {
            return Err(AdminError::Handler {
                code: "rest_forbidden".into(),
                message: "no".into(),
                status: 403,
            });
        }
        Ok(())
    }
    fn enter_classic(&self, _: &AdminCall) -> Result<Option<Box<dyn ScreenScope>>, AdminError> {
        self.note("enter_classic");
        if self.fail_classic {
            return Err(failure("classic_failed"));
        }
        Ok(Some(Box::new(self.guard("classic"))))
    }
    fn fill_legacy(&self, _: &AdminCall) -> Result<Option<Box<dyn Restore>>, AdminError> {
        self.note("fill_legacy");
        Ok(Some(Box::new(self.guard("legacy"))))
    }
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        self.note("handle");
        if self.panic_handle {
            panic!("handler panicked");
        }
        match &self.fail_handle {
            Some(e) => Err(e.clone()),
            None => Ok(AdminReply::ok(Value::from("saved"))),
        }
    }
    fn authorized_hooks(&self) -> Vec<String> {
        if !self.learned.is_empty() {
            self.note("authorized_hooks");
        }
        self.learned.clone()
    }
    fn screen_hooks(&self, _: &AdminCall, reply: &mut AdminReply) -> Result<(), AdminError> {
        self.note("screen_hooks");
        if self.fail_hooks {
            return Err(failure("hooks_failed"));
        }
        reply.headers.push(("x-hooked".into(), "1".into()));
        Ok(())
    }
}

fn failure(code: &str) -> AdminError {
    AdminError::Handler {
        code: code.into(),
        message: "failed".into(),
        status: 400,
    }
}

fn call() -> AdminCall {
    AdminCall {
        route: RouteName::new("ss-admin-api/settings-general").unwrap(),
        method: RestMethod::Post,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body: Value::Null,
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

fn steps() -> WriteSteps {
    WriteSteps {
        hooks: vec!["admin_init".into(), "sanitize_option_blogname".into()],
        classic: true,
        legacy: true,
    }
}

fn run(stage: &Recorder, steps: &WriteSteps, callbacks: &dyn Fn(&str) -> bool) -> AdminReply {
    WritePipeline {
        steps,
        has_callbacks: callbacks,
    }
    .run(stage, &call())
}

#[test]
fn steps_run_in_order() {
    let stage = Recorder::default();
    let reply = run(&stage, &steps(), &|hook| hook == "admin_init");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.headers, vec![("x-hooked".to_owned(), "1".to_owned())]);
    assert_eq!(
        *stage.log.borrow(),
        [
            "authorize",
            "fill_legacy",
            "enter_classic",
            "handle",
            "screen_hooks",
            "drop classic",
            "drop legacy"
        ]
    );
}

#[test]
fn fast_path_skips_classic_and_legacy() {
    let stage = Recorder::default();
    let reply = run(&stage, &steps(), &|_| false);
    assert_eq!(reply.status, 200);
    assert_eq!(*stage.log.borrow(), ["authorize", "handle"]);
}

#[test]
fn sanitize_option_callback_disables_fast_path() {
    let stage = Recorder::default();
    run(&stage, &steps(), &|hook| {
        hook.starts_with("sanitize_option_")
    });
    assert!(stage.log.borrow().contains(&"fill_legacy".to_owned()));
    assert!(stage.log.borrow().contains(&"enter_classic".to_owned()));
}

#[test]
fn steps_not_declared_are_not_entered() {
    let stage = Recorder::default();
    let only_legacy = WriteSteps {
        classic: false,
        ..steps()
    };
    run(&stage, &only_legacy, &|_| true);
    assert_eq!(
        *stage.log.borrow(),
        [
            "authorize",
            "fill_legacy",
            "handle",
            "screen_hooks",
            "drop legacy"
        ]
    );
}

#[test]
fn authorize_failure_stops_before_classic() {
    let stage = Recorder {
        deny: true,
        ..Recorder::default()
    };
    let reply = run(&stage, &steps(), &|_| true);
    assert_eq!(reply.status, 403);
    assert_eq!(*stage.log.borrow(), ["authorize"]);
}

#[test]
fn handler_error_still_restores() {
    let stage = Recorder {
        fail_handle: Some(AdminError::Handler {
            code: "boom".into(),
            message: "failed".into(),
            status: 400,
        }),
        ..Recorder::default()
    };
    let reply = run(&stage, &steps(), &|_| true);
    assert_eq!(reply.status, 400);
    assert_eq!(stage.drops.get(), 2);
    assert!(!stage.log.borrow().contains(&"screen_hooks".to_owned()));
    assert_eq!(stage.log.borrow().last().unwrap(), "drop legacy");
}

#[test]
fn unavailable_maps_to_501() {
    let stage = Recorder {
        fail_handle: Some(AdminError::Unavailable {
            area: "settings".into(),
        }),
        ..Recorder::default()
    };
    let reply = run(&stage, &steps(), &|_| false);
    assert_eq!(reply.status, 501);
    assert_eq!(
        reply.body.get("code"),
        Some(&Value::from("ss_admin_unavailable"))
    );
}

#[test]
fn unavailable_on_the_slow_path_maps_to_501() {
    let stage = Recorder {
        fail_handle: Some(AdminError::Unavailable {
            area: "settings".into(),
        }),
        ..Recorder::default()
    };
    let reply = run(&stage, &steps(), &|_| true);
    assert_eq!(reply.status, 501);
    assert_eq!(stage.drops.get(), 2);
}

#[test]
fn hooks_left_out_of_the_steps_take_the_fast_path() {
    // The contract: a settings save lists every `sanitize_option_{option}` in `hooks`; one left out is never asked.
    let stage = Recorder::default();
    let undeclared = WriteSteps {
        hooks: Vec::new(),
        ..steps()
    };
    run(&stage, &undeclared, &|_| true);
    assert_eq!(*stage.log.borrow(), ["authorize", "handle"]);
}

#[test]
fn classic_failure_still_restores_the_bridge() {
    let stage = Recorder {
        fail_classic: true,
        ..Recorder::default()
    };
    let reply = run(&stage, &steps(), &|_| true);
    assert_eq!(reply.status, 400);
    assert_eq!(
        *stage.log.borrow(),
        ["authorize", "fill_legacy", "enter_classic", "drop legacy"]
    );
}

#[test]
fn screen_hooks_failure_restores_classic_then_legacy() {
    let stage = Recorder {
        fail_hooks: true,
        ..Recorder::default()
    };
    let reply = run(&stage, &steps(), &|_| true);
    assert_eq!(reply.status, 400);
    let log = stage.log.borrow();
    assert_eq!(log[log.len() - 2..], ["drop classic", "drop legacy"]);
}

#[test]
fn a_panic_in_handle_still_restores() {
    let stage = Recorder {
        panic_handle: true,
        ..Recorder::default()
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(&stage, &steps(), &|_| true)
    }));
    assert!(result.is_err());
    assert_eq!(stage.drops.get(), 2);
    let log = stage.log.borrow();
    assert_eq!(log[log.len() - 2..], ["drop classic", "drop legacy"]);
}

#[test]
fn hooks_learned_while_authorizing_keep_the_slow_path() {
    let stage = Recorder {
        learned: vec!["sanitize_option_acme".into()],
        ..Recorder::default()
    };
    let undeclared = WriteSteps {
        hooks: Vec::new(),
        ..steps()
    };
    run(&stage, &undeclared, &|hook| hook == "sanitize_option_acme");
    assert_eq!(
        *stage.log.borrow(),
        [
            "authorize",
            "authorized_hooks",
            "fill_legacy",
            "enter_classic",
            "handle",
            "screen_hooks",
            "drop classic",
            "drop legacy"
        ]
    );
}

#[test]
fn learned_hooks_are_asked_for_only_after_authorize() {
    let stage = Recorder {
        deny: true,
        learned: vec!["sanitize_option_acme".into()],
        ..Recorder::default()
    };
    run(&stage, &steps(), &|_| true);
    assert_eq!(*stage.log.borrow(), ["authorize"]);
}
