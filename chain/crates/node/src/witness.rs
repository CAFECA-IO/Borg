//! Info: (20261231 - Luphia) CM-07 Caloud FR-OPS-49. The signer never sees TLS credentials.
//! A reservation precedes key use even when the next leader consumes its own vote locally.

use alloy_primitives::{B256, hex, keccak256};
use anyhow::{Context, Result, ensure};
use borgchain_chain::Chain;
use borgchain_consensus::{SignGuard, SignKind};
use borgchain_primitives::bls::BlsPublicKey;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug)]
pub(crate) struct Witness {
    scope: B256,
    failed: Arc<AtomicBool>,
}

fn scope(chain_id: u64, genesis: B256, seat: u8, generation: u8, key: &BlsPublicKey) -> B256 {
    let digest = Sha256::new()
        .chain_update(b"caloud/signing/v1\0")
        .chain_update(chain_id.to_be_bytes())
        .chain_update(genesis)
        .chain_update([seat, generation])
        .chain_update(key)
        .finalize();
    B256::from_slice(&digest)
}

impl Witness {
    pub(crate) fn for_signer(chain: &Chain, key: &BlsPublicKey) -> Result<Self> {
        let original = &chain.config().borg_bootstrap;
        let current = chain.bootstrap_at(u64::MAX);
        ensure!(original.len() == 4 && current.len() == 4, "witness requires four pinned seats");
        let i = current
            .iter()
            .position(|v| v.bls_pubkey == *key)
            .context("signer missing from pinned witness committee")?;
        let generation = u8::from(original[i].bls_pubkey != *key);
        Ok(Self {
            scope: scope(
                chain.config().chain_id,
                chain.genesis_hash(),
                (i + 1) as u8,
                generation,
                key,
            ),
            failed: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub(crate) fn stop(&self) {
        self.failed.store(true, Ordering::Release);
    }

    fn confirm(&self, operation: u8, fields: &[&[u8]], expected: B256) -> io::Result<()> {
        if self.failed() {
            return Err(io::Error::other("signer halted after witness error"));
        }
        let mut payload = self.scope.to_vec();
        for field in fields {
            payload.extend_from_slice(field);
        }
        let call = || request(operation, &payload, expected);
        let result = if tokio::runtime::Handle::try_current()
            .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
        {
            tokio::task::block_in_place(call)
        } else {
            call()
        };
        if result.is_err() {
            self.stop();
        }
        result
    }

    pub(crate) fn checkpoint(&self, before: B256, after: B256) -> io::Result<()> {
        self.confirm(b'W', &[before.as_slice(), after.as_slice()], after)
    }

    pub(crate) fn rotate(
        &self,
        epoch: u64,
        retired: u8,
        receipt: B256,
        replacement: &BlsPublicKey,
        digest: B256,
    ) -> io::Result<()> {
        self.confirm(
            b'R',
            &[
                &epoch.to_be_bytes(),
                &[retired],
                receipt.as_slice(),
                replacement.as_slice(),
                digest.as_slice(),
            ],
            digest,
        )
    }
}

impl SignGuard for Witness {
    fn allow(&self, kind: SignKind, epoch: u64, round: u64, message: &[u8]) -> bool {
        let tag = match kind {
            SignKind::Vote => b'V',
            SignKind::Proposal => b'P',
            SignKind::Timeout => b'T',
            SignKind::Randao => b'B',
        };
        let digest = keccak256(message);
        if let Err(e) = self.confirm(
            b'J',
            &[&[tag], &epoch.to_be_bytes(), &round.to_be_bytes(), digest.as_slice()],
            digest,
        ) {
            tracing::error!(?kind, epoch, round, "independent signing witness denied: {e}");
            return false;
        }
        true
    }
}

#[cfg(unix)]
fn request(operation: u8, payload: &[u8], expected: B256) -> io::Result<()> {
    let mut stream = std::os::unix::net::UnixStream::connect("/run/caloud-tpm/broker.sock")?;
    let timeout = Some(std::time::Duration::from_secs(5));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    exchange(&mut stream, operation, payload, expected)
}

#[cfg(not(unix))]
fn request(_: u8, _: &[u8], _: B256) -> io::Result<()> {
    Err(io::Error::other("Caloud requires the host broker"))
}

#[cfg(unix)]
fn exchange(
    stream: &mut (impl Read + Write),
    operation: u8,
    payload: &[u8],
    expected: B256,
) -> io::Result<()> {
    let frame = format!("{} {}\n", char::from(operation), hex::encode(payload));
    stream.write_all(frame.as_bytes())?;
    let mut reply = Vec::new();
    stream.take(66).read_to_end(&mut reply)?;
    if reply != format!("{}\n", hex::encode(expected)).as_bytes() {
        return Err(io::Error::other("independent signing witness rejected request"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caloud_and_borg_bind_the_same_chain_seat_generation_and_public_key() {
        let key = BlsPublicKey::repeat_byte(b'a');
        let genesis = B256::repeat_byte(b'g');
        let digest = scope(99432002, genesis, 1, 0, &key);
        assert_eq!(
            hex::encode(digest),
            "2d1ca7af5e61b5726aad36d4d169acd482ca0af7476f0bb096e1fc2ad497755a"
        );
        assert_ne!(digest, scope(99432002, genesis, 1, 1, &key));
        assert_ne!(digest, scope(99432002, genesis, 2, 0, &key));
        assert_ne!(digest, scope(99432002, genesis, 1, 0, &BlsPublicKey::ZERO));
    }

    #[cfg(unix)]
    #[test]
    fn missing_truncated_extra_or_stale_receipts_never_authorize() {
        use std::os::unix::net::UnixStream;
        let expected = B256::repeat_byte(0xab);
        let valid = format!("{}\n", hex::encode(expected));
        for response in [
            "",
            "ab\n",
            &"00".repeat(32),
            &format!("{}\n", "00".repeat(32)),
            &format!("{valid}x"),
            &valid,
        ] {
            let (mut a, mut b) = UnixStream::pair().unwrap();
            b.write_all(response.as_bytes()).unwrap();
            b.shutdown(std::net::Shutdown::Write).unwrap();
            let result = exchange(&mut a, b'J', &[1, 2], expected);
            assert_eq!(result.is_ok(), response == valid);
            let mut request = [0; 7];
            b.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"J 0102\n");
        }
    }
}
