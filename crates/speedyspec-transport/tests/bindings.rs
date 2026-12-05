//! The in-memory binding store: unbinding removes one operation's binding on one transport.

use speedyspec_operation_contracts::Value;
use speedyspec_transport::MemoryBindingStore;
use speedyspec_transport_contracts::BindingStore;

#[test]
fn unbind_removes_only_that_binding() {
    let store = MemoryBindingStore::new();
    store.bind("acme/report", "rest", Value::from("rest config"));
    store.bind("acme/report", "xmlrpc", Value::from("xmlrpc config"));
    store.bind("acme/other", "rest", Value::from("other"));

    store.unbind("acme/report", "rest");

    assert_eq!(store.binding("acme/report", "rest"), None);
    assert_eq!(
        store.binding("acme/report", "xmlrpc"),
        Some(Value::from("xmlrpc config"))
    );
    assert_eq!(
        store.binding("acme/other", "rest"),
        Some(Value::from("other"))
    );
    assert_eq!(store.bindings().len(), 2);
}

#[test]
fn unbind_of_an_unbound_pair_does_nothing() {
    let store = MemoryBindingStore::new();
    store.bind("acme/report", "rest", Value::from("rest config"));
    store.unbind("acme/missing", "rest");
    store.unbind("acme/report", "grpc");
    assert_eq!(store.bindings().len(), 1);
}
