use super::{Error, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroizing;

pub const PRODUCT: &str = "kirzner";
pub const ALGORITHM: &str = "aes-256-gcm";

pub struct MasterKey {
    id: String,
    bytes: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MasterKey").finish_non_exhaustive()
    }
}

impl MasterKey {
    pub fn parse(value: &str) -> Result<Self> {
        let mut bytes = Zeroizing::new([0; 32]);
        match value.len() {
            64 if value.bytes().all(|b| b.is_ascii_hexdigit()) => {
                for (i, byte) in bytes.iter_mut().enumerate() {
                    *byte =
                        u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| Error::Key)?;
                }
            }
            43 => {
                // The base64 decoder rejects nonzero trailing bits and padding.
                let mut decoded = Zeroizing::new([0u8; 33]);
                if URL_SAFE_NO_PAD
                    .decode_slice(value, &mut decoded[..])
                    .map_err(|_| Error::Key)?
                    != 32
                {
                    return Err(Error::Key);
                }
                bytes.copy_from_slice(&decoded[..32]);
            }
            _ => return Err(Error::Key),
        }
        Ok(Self {
            id: format!("{:x}", Sha256::digest(&bytes[..])),
            bytes,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

pub struct Keys {
    current: MasterKey,
    previous: Option<MasterKey>,
}

impl Keys {
    pub fn new(current: MasterKey, previous: Option<MasterKey>) -> Result<Self> {
        if previous
            .as_ref()
            .is_some_and(|previous| previous.id == current.id)
        {
            return Err(Error::Key);
        }
        Ok(Self { current, previous })
    }

    pub fn from_env() -> Result<Self> {
        let active = Zeroizing::new(std::env::var("KIRZNER_MASTER_KEY").map_err(|_| Error::Key)?);
        let previous = match std::env::var("KIRZNER_MASTER_KEY_PREVIOUS") {
            Ok(value) => Some(MasterKey::parse(&Zeroizing::new(value))?),
            Err(std::env::VarError::NotPresent) => None,
            Err(_) => return Err(Error::Key),
        };
        Self::new(MasterKey::parse(&active)?, previous)
    }

    pub(super) fn current(&self) -> &MasterKey {
        &self.current
    }
    pub(super) fn previous(&self) -> Option<&MasterKey> {
        self.previous.as_ref()
    }

    pub(super) fn select(&self, id: &str) -> Result<&MasterKey> {
        if self.current.id == id {
            return Ok(&self.current);
        }
        self.previous
            .as_ref()
            .filter(|key| key.id == id)
            .ok_or(Error::Key)
    }
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Random)?;
    Ok(bytes)
}

pub(super) fn uuid() -> Result<String> {
    let mut bytes = random::<16>()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn lower_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b[14] == b'4'
        && b"89ab".contains(&b[19])
        && b.iter().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => lower_hex(*byte),
        })
}

pub fn aad(
    id: &str,
    version: i32,
    kek_id: &str,
    purpose: &str,
    provider: &str,
    kind: &str,
) -> Result<String> {
    if !valid_id(id)
        || version <= 0
        || kek_id.len() != 64
        || !kek_id.bytes().all(lower_hex)
        || !matches!(purpose, "wrap" | "payload")
        || !provider
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase)
        || !provider
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        || !matches!(
            kind,
            "oauth_token" | "app_password" | "api_token" | "session_cookie" | "browser_session"
        )
    {
        return Err(Error::Envelope);
    }
    Ok(format!(
        "credentials|1|{PRODUCT}|{id}|{version}|{kek_id}|{purpose}|{provider}|{kind}"
    ))
}

fn aes(key: &[u8]) -> Result<aead::LessSafeKey> {
    aead::UnboundKey::new(&aead::AES_256_GCM, key)
        .map(aead::LessSafeKey::new)
        .map_err(|_| Error::Envelope)
}

fn seal(key: &[u8], aad: &str, bytes: &[u8]) -> Result<([u8; 12], Vec<u8>)> {
    let nonce = random()?;
    Ok((nonce, seal_at_nonce(key, nonce, aad, bytes)?))
}

fn seal_at_nonce(key: &[u8], nonce: [u8; 12], aad: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    let mut result = Zeroizing::new(bytes.to_vec());
    aes(key)?
        .seal_in_place_separate_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(aad),
            &mut result,
        )
        .map(|tag| [result.as_slice(), tag.as_ref()].concat())
        .map_err(|_| Error::Envelope)
}

fn open(key: &[u8], nonce: &[u8], aad: &str, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut buffer = Zeroizing::new(bytes.to_vec());
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| Error::Envelope)?;
    let len = aes(key)?
        .open_in_place(nonce, aead::Aad::from(aad), &mut buffer)
        .map_err(|_| Error::Envelope)?
        .len();
    buffer.truncate(len);
    Ok(buffer)
}

pub(super) struct Sealed {
    pub wrap_nonce: [u8; 12],
    pub wrapped_dek: Vec<u8>,
    pub payload_nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

pub(super) fn seal_envelope(
    key: &MasterKey,
    wrap_aad: &str,
    payload_aad: &str,
    payload: &[u8],
) -> Result<Sealed> {
    let dek = Zeroizing::new(random::<32>()?);
    let (payload_nonce, ciphertext) = seal(&dek[..], payload_aad, payload)?;
    let (wrap_nonce, wrapped_dek) = seal(&key.bytes[..], wrap_aad, &dek[..])?;
    Ok(Sealed {
        wrap_nonce,
        wrapped_dek,
        payload_nonce,
        ciphertext,
    })
}

pub(super) fn unwrap(
    key: &MasterKey,
    nonce: &[u8],
    aad: &str,
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    if ciphertext.len() != 48 {
        return Err(Error::Envelope);
    }
    open(&key.bytes[..], nonce, aad, ciphertext)
}

pub(super) fn rewrap(key: &MasterKey, aad: &str, dek: &[u8]) -> Result<([u8; 12], Vec<u8>)> {
    seal(&key.bytes[..], aad, dek)
}

pub(super) fn open_payload(
    dek: &[u8],
    nonce: &[u8],
    aad: &str,
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    open(dek, nonce, aad, ciphertext)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn field<'a>(value: &'a Value, key: &str) -> &'a str {
        value[key].as_str().unwrap()
    }

    fn decode(value: &Value, key: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(field(value, key)).unwrap()
    }

    #[test]
    fn cross_language_fixture_reproduces_both_wraps_and_payload() {
        let vector: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/credential-envelope-v1.json"
        ))
        .unwrap();
        let id = field(&vector, "credential_id");
        let kek_id = field(&vector, "kek_id");
        let dek = decode(&vector, "dek");
        let payload = field(&vector, "payload_json").as_bytes();
        let payload_aad = aad(id, 7, kek_id, "payload", "github", "api_token").unwrap();
        assert_eq!(payload_aad, field(&vector, "payload_aad"));
        let payload_nonce: [u8; 12] = decode(&vector, "payload_nonce").try_into().unwrap();
        let ciphertext = decode(&vector, "ciphertext");
        assert_eq!(
            seal_at_nonce(&dek, payload_nonce, &payload_aad, payload).unwrap(),
            ciphertext
        );
        for wrap in [&vector, &vector["rewrap"]] {
            let key = MasterKey::parse(field(wrap, "kek")).unwrap();
            assert_eq!(key.id(), field(wrap, "kek_id"));
            let wrap_aad = aad(id, 7, key.id(), "wrap", "github", "api_token").unwrap();
            assert_eq!(wrap_aad, field(wrap, "wrap_aad"));
            let nonce: [u8; 12] = decode(wrap, "dek_nonce").try_into().unwrap();
            let result = decode(wrap, "wrapped_dek");
            assert_eq!(
                seal_at_nonce(&key.bytes[..], nonce, &wrap_aad, &dek).unwrap(),
                result
            );
            let opened = unwrap(&key, &nonce, &wrap_aad, &result).unwrap();
            assert_eq!(&opened[..], dek);
            assert_eq!(
                &open_payload(&opened, &payload_nonce, &payload_aad, &ciphertext).unwrap()[..],
                payload
            );
            assert!(
                unwrap(
                    &key,
                    &nonce,
                    &wrap_aad.replace("|wrap|", "|payload|"),
                    &result
                )
                .is_err()
            );
            let mut changed_tag = result;
            *changed_tag.last_mut().unwrap() ^= 1;
            assert!(unwrap(&key, &nonce, &wrap_aad, &changed_tag).is_err());
        }
        for changed_aad in [
            payload_aad.replace("|1|", "|2|"),
            payload_aad.replace("|kirzner|", "|crawlab|"),
            payload_aad.replace("|7|", "|07|"),
            payload_aad.replace("|7|", "|8|"),
            payload_aad.replace(id, &id.to_ascii_uppercase()),
            payload_aad.replace(id, "01234567-89ab-4cde-8fab-0123456789aa"),
            payload_aad.replace(kek_id, &kek_id.to_ascii_uppercase()),
            payload_aad.replace(kek_id, field(&vector["rewrap"], "kek_id")),
            payload_aad.replace("|payload|", "|wrap|"),
            payload_aad.replace("|github|", "|vercel|"),
            payload_aad.replace("|api_token", "|app_password"),
        ] {
            assert!(open_payload(&dek, &payload_nonce, &changed_aad, &ciphertext).is_err());
        }
        let mut changed_tag = ciphertext;
        *changed_tag.last_mut().unwrap() ^= 1;
        assert!(open_payload(&dek, &payload_nonce, &payload_aad, &changed_tag).is_err());
        assert!(
            aad(
                &id.to_ascii_uppercase(),
                7,
                kek_id,
                "payload",
                "github",
                "api_token"
            )
            .is_err()
        );
        assert!(
            aad(
                id,
                7,
                &kek_id.to_ascii_uppercase(),
                "payload",
                "github",
                "api_token"
            )
            .is_err()
        );
        assert!(aad(id, 0, kek_id, "payload", "github", "api_token").is_err());
    }
}
