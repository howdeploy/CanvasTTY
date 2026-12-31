//! Canvas Duo v3 transport. The application protocol and permissions are shared with LAN.
//! One authenticated pair per invitation. A dropped connection never replays input.
use super::*;
use peeroxide::{JoinOpts, KeyPair, SwarmConfig, SwarmConnection, SwarmHandle};
use tokio::{
    runtime::Builder,
    time::{sleep, timeout},
};

const CLOSED: &str = "Соединение Canvas Duo закрыто";
const CONNECT: &str = "Не удалось установить прямое соединение Duo";
type Notify<'a> = &'a dyn Fn(Event) -> io::Result<()>;

fn config(bootstrap: Option<SocketAddr>) -> SwarmConfig {
    let mut options = SwarmConfig::constrained();
    options.max_parallel = 1;
    options.max_peers = 1;
    options.dht.dht.port = 0;
    if let Some(addr) = bootstrap {
        assert!(addr.ip().is_loopback());
        options.dht.dht.host = "127.0.0.1".into();
        options.dht.dht.bootstrap = vec![addr.to_string()];
        options.dht.dht.firewalled = false;
        options.dht.dht.ephemeral = Some(false);
    } else {
        options.dht.dht.bootstrap = peeroxide::DEFAULT_BOOTSTRAP
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        options.dht.dht.ephemeral = Some(true);
    }
    options
}
struct Identity {
    pair: KeyPair,
    expected: [u8; 32],
    secret: Zeroizing<[u8; 32]>,
    invitation: Option<String>,
}

pub fn host(ctx: &Context, bootstrap: Option<SocketAddr>) -> Result<Link, String> {
    let pair = KeyPair::generate();
    let seed = Zeroizing::new(pairing::random::<32>()?);
    let expected = KeyPair::from_seed(*seed).public_key;
    let secret = Zeroizing::new(pairing::random::<32>()?);
    let v = json!({"version":3,"hostKey":hex::encode(pair.public_key),"guestSeed":URL_SAFE_NO_PAD.encode(&seed[..]),"key":URL_SAFE_NO_PAD.encode(&secret[..])});
    let invitation = Some(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(v.to_string())));
    Ok(start(
        ctx,
        Identity {
            pair,
            expected,
            secret,
            invitation,
        },
        bootstrap,
    ))
}
fn parse(v: &Value) -> Result<Identity, String> {
    if v["version"] != 3 || v.as_object().is_none_or(|m| m.len() != 4) {
        return Err(BAD.into());
    }
    let public = v["hostKey"]
        .as_str()
        .filter(|s| pairing::valid(s, 32))
        .ok_or(BAD)?;
    let mut expected = [0; 32];
    hex::decode_to_slice(public, &mut expected).map_err(|_| BAD)?;
    let pair = KeyPair::from_seed(*secret(&v["guestSeed"])?);
    Ok(Identity {
        pair,
        expected,
        secret: secret(&v["key"])?,
        invitation: None,
    })
}
pub fn join(ctx: &Context, v: &Value, bootstrap: Option<SocketAddr>) -> Result<Link, String> {
    Ok(start(ctx, parse(v)?, bootstrap))
}
async fn stopped(cancel: &AtomicBool) {
    while !cancel.load(Ordering::Acquire) {
        sleep(Duration::from_millis(100)).await
    }
}
async fn connect(
    identity: Identity,
    bootstrap: Option<SocketAddr>,
    event: Notify<'_>,
) -> io::Result<(SwarmHandle, SwarmConnection)> {
    let client = identity.invitation.is_none();
    let topic = peeroxide::discovery_key(&identity.pair.public_key);
    let mut options = config(bootstrap);
    options.key_pair = Some(identity.pair);
    let setup = async {
        let (_task, node, connections) = peeroxide::spawn(options)
            .await
            .map_err(|_| io::Error::other(CONNECT))?;
        if let Some(code) = identity.invitation {
            let mut join = JoinOpts::default();
            join.client = false;
            node.join(topic, join)
                .await
                .map_err(|_| io::Error::other(CONNECT))?;
            node.flush().await.map_err(|_| io::Error::other(CONNECT))?;
            event(Event::Invitation(code))?;
        } else {
            node.join_peer(identity.expected)
                .await
                .map_err(|_| io::Error::other(CONNECT))?;
        }
        Ok::<_, io::Error>((node, connections))
    };
    let (node, mut connections) = timeout(Duration::from_secs(30), setup)
        .await
        .map_err(|_| io::Error::other(CONNECT))??;
    let until = if client { Duration::from_secs(45) } else { TTL };
    timeout(until, async {
        while let Some(conn) = connections.recv().await {
            if conn.peer.remote_public_key == identity.expected && conn.is_initiator == client {
                return Ok((node, conn));
            }
        }
        Err(io::Error::other(CLOSED))
    })
    .await
    .map_err(|_| io::Error::other(CONNECT))?
}

fn start(ctx: &Context, identity: Identity, bootstrap: Option<SocketAddr>) -> Link {
    Link::run(ctx, true, move |cancel, queue, event| {
        let rt = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .thread_name("Duo transport")
            .build()?;
        let client = identity.invitation.is_none();
        let key = identity.secret.clone();
        let connected = rt.block_on(async {
            tokio::select! {
                _=stopped(cancel)=>Err(io::Error::other(CLOSED)),
                result=connect(identity,bootstrap,event)=>result,
            }
        });
        let (node, mut conn) = connected?;
        let result = if client {
            let peer = pairing::id(16).map_err(io::Error::other)?;
            let mut frames = Frames::default();
            guest(cancel, queue, event, |command| {
                let leaving = command["action"] == "leave";
                let (id, bytes) = request(&key[..], &peer, command)?;
                let payload: Value = serde_json::from_slice(&bytes)?;
                let raw = encode(json!({"id":id,"packet":payload}))?;
                rt.block_on(async{
                    let request=async{
                        let stream=&mut conn.peer.stream;
                        stream.write(&raw).await.map_err(|_|io::Error::other(CLOSED))?;
                        loop{
                            if let Some(v)=frames.next()?{
                                if v["closed"]==true{return Err(io::Error::other(CLOSED))}
                                if v["id"]!=id||v["rejected"]==true{return Err(io::Error::other(DENIED))}
                                return unpack(&id,&key[..],&serde_json::to_vec(&v["packet"])?)
                            }
                            let data=stream.read().await.map_err(|_|io::Error::other(CLOSED))?.ok_or_else(||io::Error::other(CLOSED))?;
                            frames.push(data)?;
                        }
                    };
                    let limit=if leaving{Duration::from_millis(400)}else{Duration::from_secs(25)};
                    tokio::select!{
                        _=stopped(cancel),if !leaving=>Err(io::Error::other(CLOSED)),
                        result=timeout(limit,request)=>result.map_err(|_|io::Error::other("Duo не отвечает"))?,
                    }
                })
            })
        } else {
            rt.block_on(serve(conn, &key[..], cancel, event))
        };
        rt.block_on(async {
            let _ = timeout(Duration::from_secs(2), node.destroy()).await;
        });
        result
    })
}

#[derive(Default)]
struct Frames(Vec<u8>);
impl Frames {
    fn push(&mut self, data: Vec<u8>) -> io::Result<()> {
        if self.0.len().saturating_add(data.len()) > LIMIT * 2 {
            return Err(io::Error::other(DENIED));
        }
        if self.0.is_empty() {
            self.0 = data
        } else {
            self.0.extend_from_slice(&data)
        }
        Ok(())
    }
    fn next(&mut self) -> io::Result<Option<Value>> {
        let Some(end) = self.0.iter().position(|&c| c == b'\n') else {
            if self.0.len() >= LIMIT {
                return Err(io::Error::other(DENIED));
            }
            return Ok(None);
        };
        if end >= LIMIT {
            return Err(io::Error::other(DENIED));
        }
        let v: Value = serde_json::from_slice(&self.0[..end])?;
        if !v["id"].as_str().is_some_and(|s| pairing::valid(s, 16)) {
            return Err(io::Error::other(DENIED));
        }
        self.0.drain(..=end);
        Ok(Some(v))
    }
}
fn encode(frame: Value) -> io::Result<Vec<u8>> {
    let mut data = serde_json::to_vec(&frame)?;
    if data.len() >= LIMIT {
        return Err(io::Error::other("Слишком большой пакет Duo"));
    }
    data.push(b'\n');
    Ok(data)
}
struct Pending {
    frame: Value,
    id: String,
    reply: Receiver<Reply>,
    until: Instant,
    leave: bool,
}
async fn serve(
    conn: SwarmConnection,
    key: &[u8],
    cancel: &AtomicBool,
    event: Notify<'_>,
) -> io::Result<()> {
    let (mut input, mut output) = conn.peer.stream.into_split();
    let (tx, mut inbox) = tokio::sync::mpsc::channel(2);
    // A folder read must not block input or heartbeats; replies are matched by frame id.
    let reader = tokio::spawn(async move {
        let mut frames = Frames::default();
        while let Ok(Some(bytes)) = input.read().await {
            if frames.push(bytes).is_err() {
                break;
            }
            loop {
                match frames.next() {
                    Ok(Some(frame)) => {
                        if tx.send(frame).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => break,
                    Err(_) => return,
                }
            }
        }
    });
    let mut room = Room::default();
    let mut requests: Vec<Pending> = Vec::new();
    let connected = Instant::now();
    let result=async{
        while !cancel.load(Ordering::Acquire){
            if room.last.unwrap_or(connected).elapsed()>Duration::from_secs(15){return Err(io::Error::other(CLOSED))}
            let idle=if requests.is_empty(){100}else{10};
            tokio::select!{
                message=inbox.recv()=>{
                    let Some(mut v)=message else{break};
                    if requests.len()>=12{return Err(io::Error::other(DENIED))}
                    let request=v["id"].take();
                    let data=serde_json::to_vec(&v["packet"])?;
                    if data.len()>65536{return Err(io::Error::other(DENIED))}
                    let Some(command)=open(key,REQUEST,&data)else{return Err(io::Error::other(DENIED))};
                    let Some((id,first))=room.authorize(&command)else{return Err(io::Error::other(DENIED))};
                    let leave=command["action"]=="leave";
                    let (reply,until)=dispatch(command,first,event)?;
                    requests.push(Pending{frame:request,id,reply,until,leave});
                }
                _=sleep(Duration::from_millis(idle))=>{}
            }
            for i in (0..requests.len()).rev(){
                let pending=&requests[i];
                let value=match pending.reply.try_recv(){
                    Ok(value)=>value,
                    Err(mpsc::TryRecvError::Empty)if Instant::now()<pending.until=>continue,
                    _=>return Err(io::Error::other(CLOSED)),
                };
                let pending=requests.swap_remove(i);
                let content=seal(key,RESPONSE,response(&pending.id,value))?;
                let frame=encode(json!({"id":pending.frame,"packet":serde_json::from_slice::<Value>(&content)?}))?;
                timeout(Duration::from_secs(6),output.write(&frame)).await.map_err(|_|io::Error::other(CLOSED))?.map_err(|_|io::Error::other(CLOSED))?;
                if pending.leave{return Ok(())}
            }
        }
        Ok(())
    }.await;
    if cancel.load(Ordering::Acquire) {
        let _ = timeout(
            Duration::from_millis(350),
            output.write(b"{\"id\":\"00000000000000000000000000000000\",\"closed\":true}\n"),
        )
        .await;
    }
    let _ = timeout(Duration::from_millis(500), output.shutdown()).await;
    reader.abort();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_split_and_coalesced_frames_but_rejects_invalid_lines() {
        let id = "a".repeat(32);
        let bytes = encode(json!({"id":id,"packet":{"message":"你好"}})).unwrap();
        let mut frames = Frames::default();
        frames.push(bytes[..6].to_vec()).unwrap();
        assert!(frames.next().unwrap().is_none());
        frames
            .push([&bytes[6..], bytes.as_slice()].concat())
            .unwrap();
        for _ in 0..2 {
            assert_eq!(frames.next().unwrap().unwrap()["packet"]["message"], "你好");
        }
        assert!(frames.next().unwrap().is_none());
        assert!(Frames(vec![b'a'; LIMIT]).next().is_err());
        assert!(Frames(b"{\"id\":1}\n".to_vec()).next().is_err());
    }
    #[test]
    fn v3_invite_has_no_external_endpoint_or_relay_field() {
        let seed = URL_SAFE_NO_PAD.encode([5; 32]);
        let mut value = json!({"version":3,"key":seed,"guestSeed":seed,"hostKey":"a".repeat(64)});
        assert!(parse(&value).is_ok());
        value["version"] = json!(2);
        assert!(parse(&value).is_err());
        value["version"] = json!(3);
        value["relay"] = json!("https://example.invalid/");
        assert!(parse(&value).is_err());
        value.as_object_mut().unwrap().remove("relay");
        for name in ["key", "guestSeed", "hostKey"] {
            let mut bad = value.clone();
            bad[name] = json!("");
            assert!(parse(&bad).is_err());
        }
    }
}
