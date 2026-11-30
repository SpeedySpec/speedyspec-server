//! Areas not converted yet: `optional_port` is `None` when nothing is bound, so a handler calls nothing.

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, optional_port};
use speedyspec_admin_contracts::PageRegistry;
use speedyspec_container::Container;

#[test]
fn optional_port_none_when_unbound() {
    let container = Container::new();
    let port =
        optional_port::<dyn PageRegistry>(&container, "SpeedySpec\\Admin\\PageRegistry").unwrap();
    assert!(port.is_none());
}

#[test]
fn optional_port_some_when_bound() {
    let container = Container::new();
    container.bind_port::<dyn PageRegistry>("SpeedySpec\\Admin\\PageRegistry", |_, _| {
        Ok(Rc::new(MemoryPageRegistry::new()) as Rc<dyn PageRegistry>)
    });
    let port =
        optional_port::<dyn PageRegistry>(&container, "SpeedySpec\\Admin\\PageRegistry").unwrap();
    assert!(port.is_some());
}
