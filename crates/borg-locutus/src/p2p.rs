//! Info: (20261219 - Luphia)
//! `/borg/locutus/1` 的 libp2p 傳輸：TCP ＋ Noise ＋ Yamux，請求與回覆以 CBOR 包裝 JSON 文字
//! （和 `/borg/rpc/1.0` 相同的做法）。節點金鑰就是 Locutus 或 drone 的帳戶金鑰，Noise 驗證過的節點 ID
//! 導出送出者地址，所以請求不另外簽章；回覆則由 Locutus 簽章（`proto`）。

use crate::proto::{LocutusRequest, WireResponse, PROTOCOL};
use crate::server::LocutusServer;
use borg_rpc::auth::Key;
use borg_rpc::p2p::{address_of_peer, keypair};
use futures::StreamExt;
use libp2p::identity::PeerId;
use libp2p::request_response::{self, ProtocolSupport};
use libp2p::swarm::SwarmEvent;
use libp2p::{noise, tcp, yamux, Multiaddr, StreamProtocol, Swarm};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub json: String,
}

type Behaviour = request_response::cbor::Behaviour<Envelope, Envelope>;

fn swarm(key: &Key, request_timeout: Duration) -> Result<Swarm<Behaviour>, String> {
    let behaviour = Behaviour::new(
        [(StreamProtocol::new(PROTOCOL), ProtocolSupport::Full)],
        request_response::Config::default().with_request_timeout(request_timeout),
    );
    Ok(libp2p::SwarmBuilder::with_existing_identity(keypair(key)?)
        .with_tokio()
        .with_tcp(
            tcp::Config::default(),
            noise::Config::new,
            yamux::Config::default,
        )
        .map_err(|e| e.to_string())?
        .with_behaviour(|_| behaviour)
        .unwrap_or_else(|never| match never {})
        .with_swarm_config(|c| c.with_idle_connection_timeout(Duration::from_secs(120)))
        .build())
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct Listening {
    pub peer_id: PeerId,
    /// Info: (20261219 - Luphia) 監聽的位址（含 `/p2p/<節點 ID>`）。
    pub addrs: Vec<Multiaddr>,
}

/// Info: (20261219 - Luphia) 在背景執行緒提供服務。一次處理一個推論（後端通常一張 GPU 一次一個請求），其他請求排隊。
pub fn serve(
    server: Arc<Mutex<LocutusServer>>,
    key: &Key,
    listen: &[Multiaddr],
) -> Result<Listening, String> {
    let peer_id = keypair(key)?.public().to_peer_id();
    let kp = Key::from_bytes(&key.secret_bytes()).map_err(|e| e.to_string())?;
    let listen = listen.to_vec();
    let want = listen.len();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<Vec<Multiaddr>, String>>();
    std::thread::Builder::new()
        .name("locutus-p2p".into())
        .spawn(move || {
            let rt = match runtime() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            rt.block_on(async move {
                // Info: (20261219 - Luphia) 推論可能要數分鐘
                let mut sw = match swarm(&kp, Duration::from_secs(600)) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                for a in &listen {
                    if let Err(e) = sw.listen_on(a.clone()) {
                        let _ = ready_tx.send(Err(format!("{a}: {e}")));
                        return;
                    }
                }
                let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel::<(
                    request_response::ResponseChannel<Envelope>,
                    Envelope,
                )>();
                let mut addrs = Vec::new();
                let mut ready_tx = Some(ready_tx);
                loop {
                    tokio::select! {
                        ev = sw.select_next_some() => match ev {
                            SwarmEvent::NewListenAddr { address, .. } => {
                                addrs.push(address.with_p2p(peer_id).unwrap_or_else(|a| a));
                                if addrs.len() >= want {
                                    if let Some(tx) = ready_tx.take() {
                                        let _ = tx.send(Ok(addrs.clone()));
                                    }
                                }
                            }
                            SwarmEvent::Behaviour(request_response::Event::Message {
                                peer,
                                message: request_response::Message::Request { request, channel, .. },
                                ..
                            }) => {
                                let server = server.clone();
                                let tx = done_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let resp = match (address_of_peer(&peer), serde_json::from_str::<LocutusRequest>(&request.json)) {
                                        (None, _) => WireResponse::Refused("peer is not identified by a secp256k1 key".into()),
                                        (_, Err(e)) => WireResponse::Refused(format!("bad request: {e}")),
                                        (Some(sender), Ok(req)) => match server.lock() {
                                            Ok(mut s) => s.handle(&sender, &req, now_s()),
                                            Err(_) => WireResponse::Refused("server poisoned".into()),
                                        },
                                    };
                                    let json = serde_json::to_string(&resp).unwrap_or_default();
                                    let _ = tx.send((channel, Envelope { json }));
                                });
                            }
                            _ => {}
                        },
                        Some((channel, resp)) = done_rx.recv() => {
                            let _ = sw.behaviour_mut().send_response(channel, resp);
                        }
                    }
                }
            });
        })
        .map_err(|e| e.to_string())?;
    let addrs = ready_rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| "libp2p did not start listening".to_owned())??;
    Ok(Listening { peer_id, addrs })
}

/// Info: (20261219 - Luphia) 送出一個請求（`addr` 必須含 `/p2p/<節點 ID>`）。
pub fn call(
    key: &Key,
    addr: &Multiaddr,
    req: &LocutusRequest,
    timeout: Duration,
) -> Result<WireResponse, String> {
    let peer = addr
        .iter()
        .find_map(|p| match p {
            libp2p::multiaddr::Protocol::P2p(id) => Some(id),
            _ => None,
        })
        .ok_or("address must end with /p2p/<node id>")?;
    let json = serde_json::to_string(req).map_err(|e| e.to_string())?;
    let rt = runtime()?;
    rt.block_on(async {
        let mut sw = swarm(key, timeout)?;
        sw.dial(addr.clone()).map_err(|e| format!("dial {addr}: {e}"))?;
        let id = sw.behaviour_mut().send_request(&peer, Envelope { json });
        let deadline = tokio::time::sleep(timeout + Duration::from_secs(5));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => return Err("timed out".to_owned()),
                ev = sw.select_next_some() => match ev {
                    SwarmEvent::Behaviour(request_response::Event::Message {
                        message: request_response::Message::Response { request_id, response },
                        ..
                    }) if request_id == id => {
                        return serde_json::from_str(&response.json).map_err(|e| e.to_string());
                    }
                    SwarmEvent::Behaviour(request_response::Event::OutboundFailure { request_id, error, .. }) if request_id == id => {
                        return Err(format!("request failed: {error}"));
                    }
                    SwarmEvent::OutgoingConnectionError { error, .. } => {
                        return Err(format!("connection failed: {error}"));
                    }
                    _ => {}
                }
            }
        }
    })
}
