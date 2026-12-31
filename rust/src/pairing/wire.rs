use base64::{Engine, engine::general_purpose::STANDARD};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::{Value, json};
use sha2_current::{Digest, Sha256};
use srp::{Group, bigint::BoxedUint, groups::G2048};
use zeroize::Zeroizing;

pub const GLASSES: &str = "CanvasTTY/local-pairing/2";
pub const BAD: &str = "pairing-unavailable";
pub type Result<T> = std::result::Result<T, &'static str>;
pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|_| BAD)?;
    Ok(b)
}
pub fn id(n: usize) -> Result<String> {
    Ok(hex::encode(&random::<32>()?[..n.min(32)]))
}
pub fn valid(s: &str, n: usize) -> bool {
    s.len() == 2 * n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn decode<const N: usize>(v: &Value) -> Result<[u8; N]> {
    let s = v.as_str().filter(|s| valid(s, N)).ok_or(BAD)?;
    let mut val = [0; N];
    hex::decode_to_slice(s, &mut val).map_err(|_| BAD)?;
    Ok(val)
}
// CanvasTTY 2.2.2 uses secure-remote-password's one-byte g for the multiplier.
pub fn multiplier() -> BoxedUint {
    let modulus = G2048::generator().params().modulus().to_be_bytes();
    BoxedUint::from_be_slice_vartime(
        &Sha256::new()
            .chain_update(&modulus)
            .chain_update([2u8])
            .finalize(),
    )
}
fn cipher(key: &[u8]) -> Result<LessSafeKey> {
    UnboundKey::new(&aead::AES_256_GCM, key)
        .map(LessSafeKey::new)
        .map_err(|_| BAD)
}
pub fn seal(key: &[u8], aad: &str, body: Value) -> Result<Value> {
    let (iv, buf) = seal_bytes(key, aad, body)?;
    Ok(json!({"iv":hex::encode(iv),"data":STANDARD.encode(&buf)}))
}
pub fn seal_bytes(key: &[u8], aad: &str, body: Value) -> Result<([u8; 12], Vec<u8>)> {
    let iv = random::<12>()?;
    let mut buf = serde_json::to_vec(&body).map_err(|_| BAD)?;
    if buf.len() > 1_400_000 {
        return Err(BAD);
    }
    cipher(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(iv),
            Aad::from(aad.as_bytes()),
            &mut buf,
        )
        .map_err(|_| BAD)?;
    Ok((iv, buf))
}
pub fn open(key: &[u8], aad: &str, body: &Value, max: usize) -> Result<Value> {
    let iv = decode::<12>(&body["iv"])?;
    let text = body["data"]
        .as_str()
        .filter(|t| t.len() >= 24 && t.len() <= max)
        .ok_or(BAD)?;
    open_bytes(key, aad, iv, STANDARD.decode(text).map_err(|_| BAD)?)
}
pub fn open_bytes(key: &[u8], aad: &str, iv: [u8; 12], bytes: Vec<u8>) -> Result<Value> {
    let mut buf = Zeroizing::new(bytes);
    let data = cipher(key)?
        .open_in_place(
            Nonce::assume_unique_for_key(iv),
            Aad::from(aad.as_bytes()),
            &mut buf,
        )
        .map_err(|_| BAD)?;
    serde_json::from_slice(data).map_err(|_| BAD)
}
