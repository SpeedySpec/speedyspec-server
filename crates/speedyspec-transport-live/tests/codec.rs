use speedyspec_live_contracts::{Frame, RpcId, RpcReply, codes};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_transport_live::{decode_frame, encode_replies};

#[allow(clippy::result_large_err)]
fn single(
    frame: Frame,
) -> Result<speedyspec_live_contracts::RpcCall, (RpcId, speedyspec_live_contracts::RpcError)> {
    match frame {
        Frame::Single(call) => call,
        other => panic!("not a single call: {other:?}"),
    }
}

#[test]
fn the_spec_example_call_decodes() {
    let json = br#"{"jsonrpc":"2.0","id":7,"method":"ss-admin-api/settings-update","params":{"method":"POST","path":{"page":"general"},"query":{"a":"1"},"body":{"blogname":"Hi"}}}"#;
    let call = single(decode_frame(json).unwrap()).unwrap();
    assert_eq!(call.id, Some(RpcId::Number(7)));
    assert_eq!(call.method, "ss-admin-api/settings-update");
    assert_eq!(call.params.method, Some(RestMethod::Post));
    assert_eq!(
        call.params.path.get("page").map(String::as_str),
        Some("general")
    );
    assert_eq!(call.params.query.get("a"), Some(&Value::from("1")));
    assert_eq!(
        call.params.body.as_ref().and_then(|b| b.get("blogname")),
        Some(&Value::from("Hi"))
    );
}

#[test]
fn an_empty_batch_is_an_invalid_request() {
    let err = decode_frame(b"[]").unwrap_err();
    assert_eq!(err.code, codes::INVALID_REQUEST);
}

#[test]
fn broken_json_is_a_parse_error() {
    assert_eq!(decode_frame(b"{").unwrap_err().code, codes::PARSE_ERROR);
}

#[test]
fn a_wrong_version_keeps_the_id() {
    let call = single(decode_frame(br#"{"jsonrpc":"1.0","id":"x","method":"m"}"#).unwrap());
    let (id, err) = call.unwrap_err();
    assert_eq!(id, RpcId::String("x".into()));
    assert_eq!(err.code, codes::INVALID_REQUEST);
}

#[test]
fn number_and_string_ids_round_trip() {
    for (json, id) in [
        (
            r#"{"jsonrpc":"2.0","id":3,"method":"ss-admin-api/a"}"#,
            RpcId::Number(3),
        ),
        (
            r#"{"jsonrpc":"2.0","id":"abc","method":"ss-admin-api/a"}"#,
            RpcId::String("abc".into()),
        ),
    ] {
        let call = single(decode_frame(json.as_bytes()).unwrap()).unwrap();
        assert_eq!(call.id, Some(id.clone()));
        let reply = RpcReply::Result {
            id,
            result: Value::Null,
        };
        let bytes = encode_replies(vec![reply], false).unwrap();
        let back: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back["jsonrpc"], "2.0");
        assert_eq!(
            back["id"],
            serde_json::from_str::<serde_json::Value>(
                &json[json.find("\"id\":").unwrap() + 5..json.find(",\"method\"").unwrap()]
            )
            .unwrap()
        );
    }
}

#[test]
fn a_call_without_an_id_is_a_notification() {
    let call =
        single(decode_frame(br#"{"jsonrpc":"2.0","method":"ss-admin-api/a"}"#).unwrap()).unwrap();
    assert_eq!(call.id, None);
}

#[test]
fn params_with_wrong_shapes_answer_invalid_params() {
    let (_, err) = single(
        decode_frame(br#"{"jsonrpc":"2.0","id":1,"method":"ss-admin-api/a","params":[1]}"#)
            .unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code, codes::INVALID_PARAMS);
    let (_, err) = single(
        decode_frame(br#"{"jsonrpc":"2.0","id":1,"method":"ss-admin-api/a","params":{"body":5}}"#)
            .unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code, codes::INVALID_PARAMS);
    assert_eq!(
        err.data.as_ref().and_then(|d| d.get("reason")),
        Some(&Value::from("body"))
    );
}

#[test]
fn a_batch_decodes_in_order_and_encodes_as_an_array() {
    let json = br#"[{"jsonrpc":"2.0","id":1,"method":"ss-admin-api/a"},5]"#;
    match decode_frame(json).unwrap() {
        Frame::Batch(calls) => {
            assert_eq!(calls.len(), 2);
            assert!(calls[0].is_ok());
            assert_eq!(
                calls[1].as_ref().unwrap_err().1.code,
                codes::INVALID_REQUEST
            );
        }
        other => panic!("{other:?}"),
    }
    let bytes = encode_replies(
        vec![RpcReply::Result {
            id: RpcId::Number(1),
            result: Value::Null,
        }],
        true,
    )
    .unwrap();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .unwrap()
            .is_array()
    );
    assert!(encode_replies(Vec::new(), true).is_none());
}

#[test]
fn replies_encode_as_rest_does() {
    let result = Value::map([("z", Value::Binary(vec![1, 2, 3])), ("a", Value::Int(1))]);
    let bytes = encode_replies(
        vec![RpcReply::Result {
            id: RpcId::Number(1),
            result,
        }],
        false,
    )
    .unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains(r#""result":{"z":"AQID","a":1}"#), "{text}");
}
