use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use kirzner::credentials::crypto::{MasterKey, aad, open_payload, unwrap};
use serde_json::Value;

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect("fixture string")
}

fn bytes(value: &Value, key: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(field(value, key))
        .expect("base64url fixture")
}

#[test]
fn shared_credential_envelope_vector_opens_and_rejects_tampering() {
    let vector: Value = serde_json::from_str(include_str!("fixtures/credential-envelope-v1.json"))
        .expect("fixture JSON");
    let id = field(&vector, "credential_id");
    let version = vector["version"].as_i64().unwrap() as i32;
    let provider = field(&vector, "provider");
    let kind = field(&vector, "kind");
    let dek = bytes(&vector, "dek");
    let payload_nonce = bytes(&vector, "payload_nonce");
    let ciphertext = bytes(&vector, "ciphertext");
    let payload_aad = aad(
        id,
        version,
        field(&vector, "kek_id"),
        "payload",
        provider,
        kind,
    )
    .unwrap();
    assert_eq!(payload_aad, field(&vector, "payload_aad"));
    assert_eq!(
        &open_payload(&dek, &payload_nonce, &payload_aad, &ciphertext).unwrap()[..],
        field(&vector, "payload_json").as_bytes()
    );

    for wrap in [&vector, &vector["rewrap"]] {
        let key = MasterKey::parse(field(wrap, "kek")).unwrap();
        assert_eq!(key.id(), field(wrap, "kek_id"));
        let wrap_aad = aad(id, version, key.id(), "wrap", provider, kind).unwrap();
        assert_eq!(wrap_aad, field(wrap, "wrap_aad"));
        let nonce = bytes(wrap, "dek_nonce");
        let wrapped = bytes(wrap, "wrapped_dek");
        assert_eq!(&unwrap(&key, &nonce, &wrap_aad, &wrapped).unwrap()[..], dek);
        assert_eq!(
            &open_payload(&dek, &payload_nonce, &payload_aad, &ciphertext).unwrap()[..],
            field(&vector, "payload_json").as_bytes()
        );
        assert!(
            unwrap(
                &key,
                &nonce,
                &wrap_aad.replace("|wrap|", "|payload|"),
                &wrapped
            )
            .is_err()
        );
        assert!(unwrap(&key, &nonce, &wrap_aad, &wrapped[..wrapped.len() - 1]).is_err());
    }

    let mut modified = ciphertext.clone();
    *modified.last_mut().unwrap() ^= 1;
    assert!(open_payload(&dek, &payload_nonce, &payload_aad, &modified).is_err());
    assert!(
        open_payload(
            &dek,
            &payload_nonce,
            &payload_aad.replace("|kirzner|", "|other|"),
            &ciphertext
        )
        .is_err()
    );
    let wrong_key = vec![0; 32];
    assert!(open_payload(&wrong_key, &payload_nonce, &payload_aad, &ciphertext).is_err());
}
