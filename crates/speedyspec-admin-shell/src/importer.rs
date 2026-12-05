//! An importer screen (`admin.php?import=<id>`), answered as classic `admin.php` answers it
//! (`_wp_admin_importer_screen()` through `ClassicAdmin::importer_screen`): the classic screen with Tools > Import
//! current, the redirect to `import.php?invalid=<id>`, or classic's refusal.

use speedyspec_admin::safe_admin_path;
use speedyspec_admin_contracts::AdminReply;
use speedyspec_operation_contracts::Value;

use crate::ShellPorts;
use crate::value::php_int;

/// What an importer path answers.
pub(crate) enum Importer {
    /// Classic's refusal (`{code: "rest_forbidden", message, data: {status, markup}}`), as the REST error.
    Refused(AdminReply),
    /// An invalid importer: the admin path to go to.
    Redirect(String),
    /// An invalid importer whose redirect is not a safe admin path: the page is not found (it never falls through to
    /// another screen).
    Unsafe,
    /// The importer's classic screen (`{path, title, component, menuCurrent, legacy}`).
    Screen(Value),
}

/// The importer answer for `lookup`, or `None` when it is no importer screen.
pub(crate) fn importer_screen(ports: &ShellPorts, lookup: &str) -> Option<Importer> {
    let answer = ports.classic_admin.importer_screen(lookup)?;
    if answer.get("code").is_some() {
        let status = answer
            .get("data")
            .and_then(|data| data.get("status"))
            .map_or(403, php_int);
        return Some(Importer::Refused(AdminReply {
            status: u16::try_from(status).unwrap_or(403),
            body: answer,
            headers: Vec::new(),
        }));
    }
    if answer.get("legacy").is_none() {
        // The redirect checks its path; checked again, so that no unsafe path is ever sent.
        return Some(match answer.get("redirect") {
            Some(Value::String(path)) => {
                safe_admin_path(path).map_or(Importer::Unsafe, Importer::Redirect)
            }
            _ => Importer::Unsafe,
        });
    }
    Some(Importer::Screen(answer))
}
