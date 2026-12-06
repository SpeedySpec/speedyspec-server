//! The wire's JSON shapes, which both sides read through these types.

use speedyspec_admin_members_contracts::{
    Access, DatabaseConnection, InstallationId, NetworkFacts,
};
use speedyspec_front_wire::{
    AdmitDecision, LaunchAnswer, LinkBody, ProofClaims, Purpose, launch_associated_data,
};

const INSTALLATION: &str = "00000000-0000-4000-8000-000000000001";

#[test]
fn proof_claims_name_their_purpose_site_and_user() {
    let link = ProofClaims {
        iat: 100,
        jti: "ab".into(),
        purpose: Purpose::Link,
        site: 12,
        user: Some(5),
    };
    let json = serde_json::to_value(&link).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"iat": 100, "jti": "ab", "purpose": "link", "site": 12, "user": 5})
    );
    assert_eq!(serde_json::from_value::<ProofClaims>(json).unwrap(), link);
    let admit = ProofClaims {
        purpose: Purpose::Admit,
        user: None,
        ..link.clone()
    };
    assert!(serde_json::to_value(&admit).unwrap().get("user").is_none());
    assert!(admit.is_for(Purpose::Admit, 12, None));
    assert!(!admit.is_for(Purpose::Launch, 12, None));
    assert!(!admit.is_for(Purpose::Admit, 13, None));
    assert!(link.is_for(Purpose::Link, 12, Some(5)));
    assert!(!link.is_for(Purpose::Link, 12, Some(6)));
    assert!(!link.is_for(Purpose::Link, 12, None));
    // Claims without a purpose or a site (the old proof) do not read.
    assert!(serde_json::from_str::<ProofClaims>(r#"{"iat":1,"jti":"a"}"#).is_err());
    assert!(
        serde_json::from_str::<ProofClaims>(r#"{"iat":1,"jti":"a","purpose":"other","site":1}"#)
            .is_err()
    );
}

#[test]
fn a_proof_is_fresh_for_30_seconds_and_5_ahead() {
    let at = |iat| ProofClaims {
        iat,
        jti: String::new(),
        purpose: Purpose::Admit,
        site: 1,
        user: None,
    };
    assert!(at(1000).fresh_at(1000) && at(1000).fresh_at(1030) && at(1005).fresh_at(1000));
    assert!(!at(1000).fresh_at(1031) && !at(1006).fresh_at(1000));
    assert!(!at(i64::MIN).fresh_at(i64::MAX) && !at(i64::MAX).fresh_at(i64::MIN));
}

#[test]
fn the_admit_decision_is_tagged_by_kind() {
    let blog = AdmitDecision::Blog { blog: 3 };
    assert_eq!(
        serde_json::to_string(&blog).unwrap(),
        r#"{"kind":"blog","blog":3}"#
    );
    let database = AdmitDecision::Database {
        installation: InstallationId::parse(INSTALLATION).unwrap(),
        revision: 2,
        assertion: "a.b.c".into(),
    };
    let text = serde_json::to_string(&database).unwrap();
    assert_eq!(
        text,
        format!(
            r#"{{"kind":"database","installation":"{INSTALLATION}","revision":2,"assertion":"a.b.c"}}"#
        )
    );
    assert_eq!(
        serde_json::from_str::<AdmitDecision>(&text).unwrap(),
        database
    );
    assert!(serde_json::from_str::<AdmitDecision>(r#"{"kind":"token"}"#).is_err());
}

#[test]
fn the_launch_answer_holds_no_plain_password() {
    let answer = LaunchAnswer {
        installation: InstallationId::parse(INSTALLATION).unwrap(),
        revision: 1,
        database: DatabaseConnection {
            host: "db".into(),
            database: "m".into(),
            user: "u".into(),
            table_prefix: "wp_".into(),
            charset: None,
            collate: None,
            access: Access::ReadOnly,
        },
        network: Some(NetworkFacts {
            subdomain_install: false,
            domain: "m.test".into(),
            path: "/".into(),
            site_id: 1,
            blog_id: 1,
        }),
        home: "https://m.test".into(),
        site_url: "https://m.test".into(),
        sealed_password: "n.c".into(),
        fingerprint: "f".into(),
    };
    let json = serde_json::to_value(&answer).unwrap();
    assert!(json.get("password").is_none());
    assert_eq!(json["sealed_password"], "n.c");
    assert_eq!(json["database"]["access"], "read-only");
    assert_eq!(
        serde_json::from_value::<LaunchAnswer>(json).unwrap(),
        answer
    );
    assert!(!format!("{answer:?}").contains("n.c"));
}

#[test]
fn the_launch_associated_data_binds_site_and_jti() {
    assert_eq!(
        launch_associated_data(12, "ab"),
        b"ss-front launch v1\x0012\x00ab"
    );
    assert_ne!(
        launch_associated_data(1, "2ab"),
        launch_associated_data(12, "ab")
    );
}

#[test]
fn the_link_body_is_camel_case() {
    assert_eq!(
        serde_json::to_string(&LinkBody { local_user: 42 }).unwrap(),
        r#"{"localUser":42}"#
    );
}
