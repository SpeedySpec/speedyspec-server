//! WordPress areas not converted yet: resolve their port only when something is bound.

use std::rc::Rc;

use speedyspec_container::{Container, ContainerError};

/// The port bound at `key`, or `None` when nothing is: the caller then calls nothing.
pub fn optional_port<P: ?Sized + 'static>(
    container: &Container,
    key: &str,
) -> Result<Option<Rc<P>>, ContainerError> {
    if !container.has(key) {
        return Ok(None);
    }
    container.make_port::<P>(key).map(Some)
}
