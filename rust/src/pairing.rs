//! CanvasTTY's two original PIN-based pairing protocols. Frozen wire encodings
//! from secure-remote-password, with RustCrypto SRP operations and ring AEAD.
mod wire;
use serde_json::{Value, json};
use sha2_current::{Digest, Sha256};
use srp::{ClientG2048, Group, ServerG2048, bigint::BoxedUint, groups::G2048, utils};
use std::{
    collections::HashMap,
    net::IpAddr,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
pub use wire::*;
use zeroize::Zeroizing;

pub const TABLET: &str = "CanvasLink/v1";
pub fn pin() -> Result<String> {
    loop {
        let n = u32::from_be_bytes(random()?);
        if n < 4_294_000_000 {
            return Ok(format!("{:06}", n % 1_000_000));
        }
    }
}
struct Challenge {
    address: IpAddr,
    created: Instant,
    name: String,
    server: Zeroizing<[u8; 32]>,
    a: [u8; 256],
    b: Vec<u8>,
}
pub struct Pairing {
    user: &'static str,
    pub pin: Zeroizing<String>,
    salt: [u8; 32],
    verifier: Zeroizing<Vec<u8>>,
    pub until: Instant,
    starts: u8,
    attempts: u8,
    pending: HashMap<String, Challenge>,
}
pub struct Connection {
    pub proof: String,
    pub key: Zeroizing<[u8; 32]>,
    pub name: String,
}
impl Pairing {
    pub fn new(user: &'static str) -> Result<Self> {
        let pin = Zeroizing::new(pin()?);
        let salt = random()?;
        let verifier = Zeroizing::new(ClientG2048::<Sha256>::new().compute_verifier(
            user.as_bytes(),
            pin.as_bytes(),
            &salt,
        ));
        Ok(Self {
            user,
            pin,
            salt,
            verifier,
            until: Instant::now() + Duration::from_secs(120),
            starts: 0,
            attempts: 0,
            pending: HashMap::new(),
        })
    }
    pub fn available(&self) -> bool {
        Instant::now() < self.until && self.attempts < 5 && !self.pin.is_empty()
    }
    pub fn start(&mut self, request: &Value, address: IpAddr) -> Result<Value> {
        let tablet = self.user == TABLET;
        if !self.available() || self.starts >= if tablet { 30 } else { 10 } {
            return Err(BAD);
        }
        self.starts += 1;
        let a = decode::<256>(&request[if tablet { "A" } else { "public" }])?;
        let group = G2048::generator();
        let modulus = group.params().modulus().to_be_bytes();
        if a.iter().all(|b| *b == 0) || a.as_slice() >= modulus.as_ref() {
            return Err(BAD);
        }
        let name = if tablet {
            request["name"]
                .as_str()
                .filter(|v| v.chars().count() <= 80 && !v.chars().any(char::is_control))
                .ok_or(BAD)?
                .to_owned()
        } else {
            "Even G2".into()
        };
        let id = id(if tablet { 16 } else { 32 })?;
        let server = Zeroizing::new(random::<32>()?);
        let b = ServerG2048::<Sha256>::new()
            .compute_b_pub(
                &BoxedUint::from_be_slice_vartime(&server[..]),
                &multiplier(),
                &BoxedUint::from_be_slice_vartime(&self.verifier),
            )
            .to_be_bytes()
            .to_vec();
        let salt = hex::encode(self.salt);
        let response = if tablet {
            json!({"id":id,"B":hex::encode(&b),"user":self.user,"salt":salt})
        } else {
            json!({"id":id,"public":hex::encode(&b),"salt":salt})
        };
        self.pending
            .retain(|_, c| c.created.elapsed() < Duration::from_secs(30));
        self.pending.insert(
            id,
            Challenge {
                address,
                created: Instant::now(),
                name,
                server,
                a,
                b,
            },
        );
        Ok(response)
    }
    pub fn finish(&mut self, request: &Value, address: IpAddr) -> Result<Connection> {
        if !self.available() {
            return Err(BAD);
        }
        self.attempts += 1;
        let challenge = self
            .pending
            .remove(request["id"].as_str().ok_or(BAD)?)
            .ok_or(BAD)?;
        if challenge.address != address || challenge.created.elapsed() >= Duration::from_secs(30) {
            return Err(BAD);
        }
        let received = decode::<32>(&request["proof"])?;
        let u = utils::compute_u::<Sha256>(&challenge.a, &challenge.b);
        let secret = ServerG2048::<Sha256>::new()
            .compute_premaster_secret(
                &BoxedUint::from_be_slice_vartime(&challenge.a),
                &BoxedUint::from_be_slice_vartime(&self.verifier),
                &u,
                &BoxedUint::from_be_slice_vartime(&challenge.server[..]),
            )
            .to_be_bytes();
        let key = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(&secret)));
        let expected = utils::compute_m1_rfc5054::<Sha256>(
            &G2048::generator(),
            true,
            self.user.as_bytes(),
            &self.salt,
            &challenge.a,
            &challenge.b,
            &key[..],
        );
        if !bool::from(received.ct_eq(expected.as_slice())) {
            return Err(BAD);
        }
        let proof = hex::encode(utils::compute_m2::<Sha256>(
            &challenge.a,
            &expected,
            &key[..],
        ));
        self.pending.clear();
        self.pin.clear();
        self.until = Instant::now();
        Ok(Connection {
            proof,
            key,
            name: challenge.name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    #[test]
    fn pin_is_ephemeral_and_bound_to_client() {
        let ip = "127.0.0.1".parse().unwrap();
        let mut p = Pairing::new(TABLET).unwrap();
        assert_eq!(p.pin.len(), 6);
        assert!(
            p.start(&json!({"A":"0".repeat(512),"name":"fixture"}), ip)
                .is_err()
        );
        p.until = Instant::now();
        assert!(!p.available());
        assert!(
            p.start(&json!({"A":"1".repeat(512),"name":"fixture"}), ip)
                .is_err()
        );
        let key = random::<32>().unwrap();
        let data = json!({"screen":"fixture"});
        let packet = seal(&key, "one", data.clone()).unwrap();
        assert_eq!(open(&key, "one", &packet, 4096).unwrap(), data);
        assert!(open(&key, "two", &packet, 4096).is_err());
    }
    #[test]
    #[ignore = "uses original CanvasTTY secure-remote-password client"]
    fn original_clients() {
        let dir = std::path::PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap());
        let ip = "127.0.0.1".parse().unwrap();
        for user in [TABLET, GLASSES] {
            let mut p = Pairing::new(user).unwrap();
            let mut child=Command::new("node").current_dir(dir.parent().unwrap()).arg("-e").arg(r#"
const c=require('secure-remote-password/client'), r=require('node:readline').createInterface({input:process.stdin});
const e=c.generateEphemeral();
console.log(JSON.stringify({public:e.public,A:e.public,name:'fixture'}));
let s;
r.on('line',line=>{const x=JSON.parse(line);
if(!s){s=c.deriveSession(e.secret,x.B||x.public,x.salt,x.user,c.derivePrivateKey(x.salt,x.user,x.pin));console.log(JSON.stringify({id:x.id,proof:s.proof}));}
else{c.verifySession(e.public,s,x.proof);if(x.key!==s.key)process.exit(2);r.close()}
});
"#).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let mut input = child.stdin.take().unwrap();
            let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
            let begin = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            let mut challenge = p.start(&begin, ip).unwrap();
            challenge["user"] = json!(user);
            challenge["pin"] = json!(&*p.pin);
            writeln!(input, "{challenge}").unwrap();
            let response = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            let approved = p
                .finish(&response, ip)
                .expect("official client authentication");
            assert!(p.finish(&response, ip).is_err());
            writeln!(
                input,
                "{}",
                json!({"key":hex::encode(approved.key.as_slice()),"proof":approved.proof})
            )
            .unwrap();
            drop(input);
            assert!(child.wait().unwrap().success());
        }
    }
}
