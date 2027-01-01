//! Info: (20261219 - Luphia) P2P options shared by the devnet producer and followers.

use anyhow::{Context, Result};
use borgchain_net::{NetConfig, NetEvent, NetHandle};
use borgchain_sync::ChainBlocks;
use libp2p::{Multiaddr, PeerId};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::mpsc;

// Info: (20261219 - Luphia)
/// P2P options.
#[derive(Debug, Clone, clap::Args)]
pub struct P2pArgs {
    // Info: (20261219 - Luphia)
    /// P2P port (QUIC/UDP and TCP).
    #[arg(long, default_value_t = borgchain_net::DEFAULT_PORT)]
    pub p2p_port: u16,
    // Info: (20261219 - Luphia)
    /// Listen address for P2P (defaults to all interfaces).
    #[arg(long, default_value = "0.0.0.0")]
    pub p2p_host: String,
    // Info: (20261219 - Luphia)
    /// Node identity key (ed25519, created if missing). Defaults to `<datadir>/node.key`.
    #[arg(long)]
    pub node_key: Option<PathBuf>,
    // Info: (20261219 - Luphia)
    /// Peers to connect to at start, e.g. `/ip4/1.2.3.4/udp/8017/quic-v1/p2p/12D3...`.
    #[arg(long)]
    pub bootnode: Vec<Multiaddr>,
    // Info: (20261219 - Luphia)
    /// Use the built-in mainnet bootstrap nodes (node001–node009.cafeca.io).
    #[arg(long)]
    pub mainnet_bootnodes: bool,
    // Info: (20261219 - Luphia)
    /// Relay connections for peers behind NAT (circuit relay v2). For nodes with a public
    /// address; nodes behind NAT find relays and use them automatically.
    #[arg(long)]
    pub relay_server: bool,
}

impl P2pArgs {
    // Info: (20261219 - Luphia)
    /// Starts the network for `chain`.
    pub async fn start(
        &self,
        datadir: &Path,
        chain: Arc<borgchain_chain::Chain>,
        producer: Option<PeerId>,
    ) -> Result<(NetHandle, mpsc::Receiver<NetEvent>)> {
        let key_path = self.node_key.clone().unwrap_or_else(|| datadir.join("node.key"));
        let keypair = borgchain_net::load_or_create_key(&key_path)
            .with_context(|| format!("node key {}", key_path.display()))?;
        self.start_with_identity(chain, producer, keypair).await
    }

    /// Info: (20261220 - Luphia) Use a previously authenticated identity without writing a plaintext node key.
    pub async fn start_with_identity(
        &self,
        chain: Arc<borgchain_chain::Chain>,
        producer: Option<PeerId>,
        keypair: libp2p::identity::Keypair,
    ) -> Result<(NetHandle, mpsc::Receiver<NetEvent>)> {
        self.start_network(chain, producer, keypair, false).await
    }

    // Info: (20270101 - Luphia) Borg patch CM-03. Bootstrap identities are provisioned separately.
    pub(crate) async fn start_network(
        &self,
        chain: Arc<borgchain_chain::Chain>,
        producer: Option<PeerId>,
        keypair: libp2p::identity::Keypair,
        pinned: bool,
    ) -> Result<(NetHandle, mpsc::Receiver<NetEvent>)> {
        let listen = vec![
            format!("/ip4/{}/udp/{}/quic-v1", self.p2p_host, self.p2p_port).parse()?,
            format!("/ip4/{}/tcp/{}", self.p2p_host, self.p2p_port).parse()?,
        ];
        let mut bootnodes = self.bootnode.clone();
        if self.mainnet_bootnodes {
            bootnodes.extend(borgchain_net::mainnet_bootnodes());
        }
        let fork_id = chain.fork_id()?;
        let checker = chain.clone();
        let fork_check = borgchain_net::ForkCheck(Arc::new(move |remote: &str| {
            use borgchain_primitives::forks::{Compatibility, ForkId, check, forks};
            let Ok(remote) = remote.parse::<ForkId>() else {
                return borgchain_net::PeerRules::Incompatible;
            };
            let head = checker.head().map(|h| h.number).unwrap_or(0);
            match check(&checker.genesis_hash(), forks(checker.config().chain_id), head, &remote) {
                Compatibility::Compatible => borgchain_net::PeerRules::Compatible,
                Compatibility::PeerKnowsNewerFork => borgchain_net::PeerRules::Newer,
                Compatibility::Incompatible => borgchain_net::PeerRules::Incompatible,
            }
        }));
        let cfg = NetConfig {
            chain_id: chain.config().chain_id,
            keypair,
            listen,
            bootnodes,
            producer,
            fork_id: fork_id.to_string(),
            fork_check: Some(fork_check),
            relay_server: self.relay_server,
            agent: crate::CLIENT_VERSION.to_string(),
        };
        let source = Arc::new(ChainBlocks(chain));
        let (net, events) = if pinned {
            borgchain_net::start_pinned(cfg, source).await?
        } else {
            borgchain_net::start(cfg, source).await?
        };
        tracing::info!(peer_id = %net.peer_id(), "p2p identity");
        Ok((net, events))
    }
}
