//! Info: (20261219 - Luphia)
//! libp2p 傳輸：`/borg/rpc/1.0`（PLAN §11）。
//!
//! - 節點金鑰就是帳戶金鑰（secp256k1），節點 ID 由它導出。Noise 在連線建立時就驗證了對方的節點 ID，
//!   所以這個通道的請求**不需要另外簽章**：由節點 ID 取出公鑰、導出地址，再依地址判斷角色（PLAN §11.2）。
//! - 同一組方法、同樣的 JSON-RPC 內容，以 CBOR 編碼。
//! - 目前使用 TCP + Noise + Yamux；QUIC、打洞與中繼在之後加入。

use crate::auth::Key;
use crate::{err, RpcError, Server, ERR_AUTH, ERR_INTERNAL};
use futures::StreamExt;
use libp2p::identity::{self, PeerId};
use libp2p::request_response::{self, ProtocolSupport};
use libp2p::swarm::SwarmEvent;
use libp2p::{noise, tcp, yamux, Multiaddr, StreamProtocol, Swarm};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha3::{Digest, Keccak256};
use std::sync::Arc;
use std::time::Duration;

pub use libp2p::{Multiaddr as Addr, PeerId as NodeId};

pub const PROTOCOL: &str = "/borg/rpc/1.0";

/// Info: (20261219 - Luphia) 請求。參數以 JSON 文字傳送：`serde_json::Value` 經 CBOR 往返並不精確（例如 null 會變成空陣列）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct P2pRequest {
    pub method: String,
    pub params_json: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct P2pResponse {
    #[serde(default)]
    pub result_json: Option<String>,
    #[serde(default)]
    pub error: Option<RpcError>,
}

type Behaviour = request_response::cbor::Behaviour<P2pRequest, P2pResponse>;

/// Info: (20261219 - Luphia) 帳戶金鑰 → libp2p 金鑰。
pub fn keypair(key: &Key) -> Result<identity::Keypair, String> {
    let sk = identity::secp256k1::SecretKey::try_from_bytes(key.secret_bytes())
        .map_err(|e| e.to_string())?;
    Ok(identity::Keypair::from(identity::secp256k1::Keypair::from(
        sk,
    )))
}

pub fn peer_id(key: &Key) -> Result<PeerId, String> {
    Ok(keypair(key)?.public().to_peer_id())
}

/// Info: (20261219 - Luphia) 節點 ID → 帳戶地址（只接受 secp256k1 金鑰的節點）。
pub fn address_of_peer(peer: &PeerId) -> Option<String> {
    let bytes = peer.to_bytes();
    // Info: (20261219 - Luphia) identity multihash：0x00、長度、protobuf 編碼的公鑰
    if bytes.len() < 2 || bytes[0] != 0x00 {
        return None;
    }
    let pk = identity::PublicKey::try_decode_protobuf(&bytes[2..]).ok()?;
    let secp = pk.try_into_secp256k1().ok()?;
    let h = Keccak256::digest(&secp.to_bytes_uncompressed()[1..]);
    Some(format!("0x{}", hex::encode(&h[12..])))
}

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

/// Info: (20261219 - Luphia) 執行中的 libp2p 服務。
pub struct P2pServer {
    pub peer_id: PeerId,
    /// Info: (20261219 - Luphia) 實際監聽的位址（含 `/p2p/<節點 ID>`）。
    pub addrs: Vec<Multiaddr>,
}

/// Info: (20261219 - Luphia) 啟動 libp2p 服務（背景執行緒）。等到每個監聽位址都就緒才回傳。
pub fn serve(server: Arc<Server>, key: &Key, listen: &[Multiaddr]) -> Result<P2pServer, String> {
    let peer_id = peer_id(key)?;
    let kp = Key::from_bytes(&key.secret_bytes()).map_err(|e| e.to_string())?;
    let listen = listen.to_vec();
    let want = listen.len();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<Vec<Multiaddr>, String>>();
    std::thread::Builder::new()
        .name("borg-p2p".into())
        .spawn(move || {
            let rt = match runtime() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            rt.block_on(async move {
                let mut sw = match swarm(&kp, Duration::from_secs(90)) {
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
                let (done_tx, mut done_rx) =
                    tokio::sync::mpsc::unbounded_channel::<(request_response::ResponseChannel<P2pResponse>, P2pResponse)>();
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
                                // Info: (20261219 - Luphia) 方法可能長輪詢（borg_events wait），放到阻塞執行緒
                                tokio::task::spawn_blocking(move || {
                                    let r = match address_of_peer(&peer) {
                                        None => Err(err(ERR_AUTH, "peer is not identified by a secp256k1 key")),
                                        Some(addr) => match serde_json::from_str::<Value>(&request.params_json) {
                                            Ok(params) => server.dispatch_as(&addr, &request.method, &params),
                                            Err(e) => Err(err(crate::ERR_PARSE, e.to_string())),
                                        },
                                    };
                                    let resp = match r {
                                        Ok(v) => P2pResponse { result_json: Some(v.to_string()), error: None },
                                        Err(e) => P2pResponse { result_json: None, error: Some(e) },
                                    };
                                    let _ = tx.send((channel, resp));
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
    Ok(P2pServer { peer_id, addrs })
}

/// Info: (20261219 - Luphia) 以節點 ID 直連呼叫（`addr` 必須含 `/p2p/<節點 ID>`）。
pub fn call(
    key: &Key,
    addr: &Multiaddr,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, RpcError> {
    let peer = addr
        .iter()
        .find_map(|p| match p {
            libp2p::multiaddr::Protocol::P2p(id) => Some(id),
            _ => None,
        })
        .ok_or_else(|| err(crate::ERR_PARAMS, "address must end with /p2p/<node id>"))?;
    let rt = runtime().map_err(|e| err(ERR_INTERNAL, e))?;
    rt.block_on(async {
        let mut sw = swarm(key, timeout).map_err(|e| err(ERR_INTERNAL, e))?;
        sw.dial(addr.clone()).map_err(|e| err(ERR_INTERNAL, format!("dial {addr}: {e}")))?;
        let id = sw.behaviour_mut().send_request(
            &peer,
            P2pRequest {
                method: method.to_owned(),
                params_json: params.to_string(),
            },
        );
        let deadline = tokio::time::sleep(timeout + Duration::from_secs(5));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => return Err(err(ERR_INTERNAL, "timed out")),
                ev = sw.select_next_some() => match ev {
                    SwarmEvent::Behaviour(request_response::Event::Message {
                        message: request_response::Message::Response { request_id, response },
                        ..
                    }) if request_id == id => {
                        return match (response.result_json, response.error) {
                            (_, Some(e)) => Err(e),
                            (Some(v), None) => serde_json::from_str(&v).map_err(|e| err(crate::ERR_PARSE, e.to_string())),
                            (None, None) => Ok(Value::Null),
                        };
                    }
                    SwarmEvent::Behaviour(request_response::Event::OutboundFailure { request_id, error, .. }) if request_id == id => {
                        return Err(err(ERR_INTERNAL, format!("request failed: {error}")));
                    }
                    SwarmEvent::OutgoingConnectionError { error, .. } => {
                        return Err(err(ERR_INTERNAL, format!("connection failed: {error}")));
                    }
                    _ => {}
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_id_maps_back_to_the_account_address() {
        let k = Key::generate().unwrap();
        let id = peer_id(&k).unwrap();
        assert_eq!(address_of_peer(&id).as_deref(), Some(k.address().as_str()));
        // Info: (20261219 - Luphia) 非 secp256k1 的節點不被接受
        let ed = identity::Keypair::generate_ed25519();
        assert_eq!(address_of_peer(&ed.public().to_peer_id()), None);
    }
}
