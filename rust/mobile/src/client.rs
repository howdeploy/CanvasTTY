use crate::{window, wire::*};
use js_sys::Date;
use serde_json::{Value, json};
use sha2_current::{Digest, Sha256};
use srp::{ClientG2048, Group, bigint::BoxedUint, groups::G2048, utils};
use subtle::ConstantTimeEq;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, Headers, RequestCredentials, RequestInit, RequestRedirect, Response};
use zeroize::Zeroizing;

const SAVED: &str = "canvastty.mobile.pairing.v1";
const UNAVAILABLE: &str = "Connection unavailable. Check CanvasTTY on the paired computer.";
pub const UNTRUSTED: &str = "Open this companion through Tailscale Serve HTTPS or USB reverse loopback. A secure context with Web Crypto is required.";
pub fn origin() -> Result<String> {
    let w = window();
    let loc = w.location();
    let origin = loc.origin().map_err(|_| UNTRUSTED)?;
    if w.is_secure_context()
        && w.crypto().is_ok_and(|c| !c.subtle().is_undefined())
        && (origin.starts_with("http://127.0.0.1:")
            || origin.starts_with("https://") && origin.ends_with(".ts.net"))
    {
        Ok(origin)
    } else {
        Err(UNTRUSTED)
    }
}
pub fn load(key: &str) -> Option<String> {
    window().local_storage().ok()??.get_item(key).ok()?
}
pub fn store(key: &str, v: &Value) -> Result<()> {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|s| s.set_item(key, &v.to_string()).ok())
        .ok_or("This browser could not save the pairing. Enable storage for this site.")
}
pub fn forget() {
    if let Ok(Some(storage)) = window().local_storage() {
        let _ = storage.remove_item(SAVED);
    }
}

async fn fetch(path: &str, body: Option<&Value>) -> Result<Value> {
    let options = RequestInit::new();
    options.set_credentials(RequestCredentials::Omit);
    options.set_redirect(RequestRedirect::Error);
    options.set_signal(Some(&AbortSignal::timeout_with_u32(15_000)));
    if let Some(body) = body {
        let headers = Headers::new().map_err(|_| UNAVAILABLE)?;
        headers
            .set("Content-Type", "application/json")
            .map_err(|_| UNAVAILABLE)?;
        options.set_method("POST");
        options.set_headers_headers(&headers);
        options.set_body_opt_str(Some(&body.to_string()));
    }
    let response = JsFuture::from(window().fetch_with_str_and_init(path, &options))
        .await
        .map_err(|_| UNAVAILABLE)?
        .dyn_into::<Response>()
        .map_err(|_| UNAVAILABLE)?;
    if !response.ok() {
        return Err(UNAVAILABLE);
    }
    let text = JsFuture::from(response.text().map_err(|_| UNAVAILABLE)?)
        .await
        .map_err(|_| UNAVAILABLE)?;
    serde_json::from_str(&text.as_string().ok_or(BAD)?).map_err(|_| BAD)
}

fn field(v: &Value, n: usize) -> Result<&str> {
    v.as_str().filter(|s| valid(s, n)).ok_or(BAD)
}

#[derive(Clone)]
pub struct Client(Value);
impl Client {
    pub fn load_saved() -> Option<Self> {
        let raw = load(SAVED)?;
        let v: Value = serde_json::from_str(&raw).ok()?;
        let c = &v["connection"];
        if !matches!(v["state"].as_str(), Some("pending" | "approved"))
            || field(&v["token"], 32).is_err()
            || c["version"] != 1
            || field(&c["deviceId"], 16).is_err()
            || field(&c["key"], 32).is_err()
            || field(&c["computer"], 32).is_err()
            || c["origins"] != json!([origin().ok()?])
        {
            return None;
        }
        Some(Self(v))
    }
    pub fn pending(&self) -> bool {
        self.0["state"] == "pending"
    }
    pub fn approved(&mut self) -> Result<()> {
        self.0["state"] = json!("approved");
        store(SAVED, &self.0)
    }
    async fn request(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let c = &self.0["connection"];
        if c["origins"] != json!([origin()?]) {
            return Err(UNTRUSTED);
        }
        let computer = field(&c["computer"], 32)?;
        let key = Zeroizing::new(decode::<32>(&c["key"])?);
        let id = id(16)?;
        let (field_name, label, owner) = if c["deviceId"].is_string() {
            ("deviceId", "device", field(&c["deviceId"], 16)?)
        } else {
            ("bootstrapId", "bootstrap", field(&c["bootstrapId"], 32)?)
        };
        let route = format!("CanvasTTY/local/1/{computer}/{label}/{owner}/{id}");
        let mut payload = json!({"path":path,"method":if body.is_some(){"POST"}else{"GET"},"sentAt":Date::now() as u64,"token":self.0["token"]});
        if let Some(v) = body {
            payload["body"] = v
        }
        let mut request = seal(&key[..], &format!("{route}/request"), payload)?;
        request["version"] = json!(1);
        request["id"] = json!(id);
        request[field_name] = json!(owner);
        let res = fetch("/g2/link", Some(&request)).await?;
        if res["version"] != 1 || res["id"] != id || res[field_name] != owner {
            return Err(BAD);
        }
        let mut reply = open(&key[..], &format!("{route}/response"), &res, 1_900_000)?;
        if !matches!(reply["status"].as_u64(), Some(200..=299)) {
            return Err("Request declined. Check the session and permissions on the desktop.");
        }
        Ok(reply["body"].take())
    }
    pub async fn status(&self) -> Result<Value> {
        self.request("/g2/api/pair-status", None).await
    }
    pub async fn action(&self, action: Value) -> Result<Value> {
        self.request(
            "/g2/api/mobile",
            Some(json!({"version":1,"id":id(16)?,"sentAt":Date::now() as u64,"action":action})),
        )
        .await
    }
}

pub async fn pair(code: String) -> Result<Client> {
    let origin = origin()?;
    let code = Zeroizing::new(code);
    if code.len() != 6 || !code.bytes().all(|v| v.is_ascii_digit()) {
        return Err("Enter the six-digit code shown by CanvasTTY.");
    }
    let offer = fetch("/g2/discover", None).await?;
    if offer["version"] != 2 || offer["type"] != "canvastty-local" || offer["pairing"] != true {
        return Err("Request a new code on the desktop.");
    }
    let client = ClientG2048::<Sha256>::new();
    let secret = Zeroizing::new(random::<32>()?);
    let a = BoxedUint::from_be_slice_vartime(&secret[..]);
    let public = client.compute_g_x(&a).to_be_bytes();
    let challenge = fetch(
        "/g2/pair-start",
        Some(&json!({"public":hex::encode(&public)})),
    )
    .await?;
    let challenge_id = field(&challenge["id"], 32)?;
    let salt = decode::<32>(&challenge["salt"])?;
    let server = decode::<256>(&challenge["public"])?;
    let group = G2048::generator();
    if server.iter().all(|b| *b == 0)
        || server.as_slice() >= group.params().modulus().to_be_bytes().as_ref()
    {
        return Err(BAD);
    }
    let identity =
        ClientG2048::<Sha256>::compute_identity_hash(GLASSES.as_bytes(), code.as_bytes());
    let x = ClientG2048::<Sha256>::compute_x(&identity, &salt);
    let u = utils::compute_u::<Sha256>(&public, &server);
    let shared = client
        .compute_premaster_secret(
            &BoxedUint::from_be_slice_vartime(&server),
            &multiplier(),
            &x,
            &a,
            &u,
        )
        .to_be_bytes();
    let key = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(&shared)));
    let m1 = utils::compute_m1_rfc5054::<Sha256>(
        &group,
        true,
        GLASSES.as_bytes(),
        &salt,
        &public,
        &server,
        &key[..],
    );
    let reply = fetch(
        "/g2/pair-finish",
        Some(&json!({"id":challenge_id,"proof":hex::encode(m1)})),
    )
    .await?;
    let m2 = utils::compute_m2::<Sha256>(&public, &m1, &key[..]);
    if !bool::from(decode::<32>(&reply["proof"])?.ct_eq(m2.as_slice())) {
        return Err(BAD);
    }
    let packet = &reply["packet"];
    let id = field(&packet["id"], 16)?;
    let aad = format!("CanvasTTY/local/1/{challenge_id}/legacy/{id}/response");
    let mut bootstrap = open(&key[..], &aad, packet, 16_384)?;
    let mut connection = bootstrap["connection"].take();
    if bootstrap["code"] != code.as_str()
        || connection["version"] != 1
        || connection["bootstrapId"] != challenge_id
        || !connection["origins"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v == &origin))
        || connection["key"] != hex::encode(&key[..])
    {
        return Err(BAD);
    }
    connection["origins"] = json!([origin]);
    let mut next = Client(json!({"connection":connection,"token":"","state":"pending"}));
    let response = next
        .request(
            "/g2/api/pair",
            Some(json!({"code":code.as_str(),"name":"CanvasTTY Web Companion"})),
        )
        .await?;
    if response["state"] != "pending" {
        return Err(BAD);
    }
    next.0["token"] = json!(field(&response["token"], 32)?);
    let c = &mut next.0["connection"];
    c.as_object_mut().ok_or(BAD)?.remove("bootstrapId");
    c["deviceId"] = json!(field(&response["id"], 16)?);
    c["key"] = json!(field(&response["transportKey"], 32)?);
    store(SAVED, &next.0)?;
    Ok(next)
}
