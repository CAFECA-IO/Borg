//! Info: (20261219 - Luphia)
//! 推論付款通道（CHAIN.md §4.11；M6 第 1 階段「生命」）：鏈上的 `locutus.free` 為 0 時，drone 對每個公開的
//! Locutus 開一條通道，每次推論後簽一張累計憑證，附在下一個請求裡；Locutus 定期兌付最新的一張。
//!
//! 簽出的累計記在 `state/channels.json`：重新啟動後從 `max(本機紀錄, 鏈上已兌付)` 接著簽。只看鏈上會簽出比
//! Locutus 手上那張更小的累計，被拒收。

use borg_chain::eth::Addr;
use borg_chain::rpc::{
    sign_digest, split_voucher_digest, voucher_digest, ChannelInfo, WEI_PER_MICRO,
};
use borg_chain::RpcChain;
use borg_llm::{Channel, Voucher, VoucherSigner};
use borg_types::MicroNanite;
use k256::ecdsa::SigningKey;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Info: (20261219 - Luphia) 通道編號 → 最後簽出的（累計、其中 Collective 部分），micro-nanite。
pub type Ledger = BTreeMap<u64, (MicroNanite, MicroNanite)>;

static LEDGER_LOCK: Mutex<()> = Mutex::new(());

pub fn ledger_path(root: &Path) -> PathBuf {
    root.join("state").join("channels.json")
}

pub fn load_ledger(path: &Path) -> Ledger {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn record(path: &Path, ch: u64, v: &Voucher) -> Result<(), String> {
    let _g = LEDGER_LOCK.lock().map_err(|e| e.to_string())?;
    let mut l = load_ledger(path);
    let e = l.entry(ch).or_insert((0, 0));
    if v.cumulative >= e.0 {
        *e = (v.cumulative, v.collective);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&l).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn wei(m: MicroNanite) -> u128 {
    m as u128 * WEI_PER_MICRO
}

fn micro(w: u128) -> MicroNanite {
    (w / WEI_PER_MICRO).min(MicroNanite::MAX as u128) as MicroNanite
}

/// Info: (20261219 - Luphia) 對憑證簽章（鏈上的憑證摘要；有 Collective 部分時用分項摘要），並記下簽出的累計。
pub fn sign(key: &SigningKey, chain_id: u64, ledger: &Path, v: &Voucher) -> Result<String, String> {
    let ch: u64 = v
        .channel
        .parse()
        .map_err(|_| format!("channel {}: not a chain channel id", v.channel))?;
    let d = if v.collective == 0 {
        voucher_digest(chain_id, ch, wei(v.cumulative))
    } else {
        split_voucher_digest(chain_id, ch, wei(v.cumulative), wei(v.collective))
    };
    let sig = sign_digest(key, &d)?;
    record(ledger, ch, v)?;
    Ok(format!("0x{}", hex::encode(sig)))
}

pub fn signer(key: SigningKey, chain_id: u64, ledger: PathBuf) -> VoucherSigner {
    Arc::new(move |v: &Voucher| sign(&key, chain_id, &ledger, v))
}

/// Info: (20261219 - Luphia) 開通道的結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub id: u64,
    pub info: ChannelInfo,
    /// Info: (20261219 - Luphia) 這次新開或補了押金。
    pub funded: bool,
}

/// Info: (20261219 - Luphia)
/// 開通道的押金從哪裡來（CHAIN.md §4.11；PLAN §7.2「思考津貼與成熟期預支」）：先用可動用的餘額（餘額 − 轉出
/// 下限），不夠的部分用成熟期預支。回傳（從餘額鎖的, 預支的）；兩者都是 0 表示開不了。
pub fn funding(
    deposit: MicroNanite,
    spendable: MicroNanite,
    credit_available: MicroNanite,
) -> (MicroNanite, MicroNanite) {
    let from_balance = deposit.min(spendable);
    let credit = (deposit - from_balance).min(credit_available);
    (from_balance, credit)
}

/// Info: (20261219 - Luphia)
/// 確保對 `operator` 有一條開著的通道；沒有就開一條鎖 `deposit`（餘額不夠的部分用成熟期預支，餘額 0 出生的
/// drone 第一天就能思考）；剩不到四分之一時從餘額補（預支只能在開通道時用）。
pub fn ensure(
    c: &RpcChain,
    operator: &Addr,
    deposit: MicroNanite,
    ledger: &Ledger,
) -> Result<Opened, String> {
    let me = c.address();
    let mut id = c.channel_id(&me, operator).map_err(|e| e.to_string())?;
    let mut funded = false;
    let life = c.life_of(&me).map_err(|e| e.to_string())?;
    let spendable = life
        .balance
        .saturating_sub(life.floor)
        .saturating_sub(life.debt);
    if id == 0 || c.channel_of(id).map_err(|e| e.to_string())?.status != 1 {
        let (amount, credit) = funding(deposit, spendable, life.credit_available);
        if amount + credit == 0 {
            return Err("no spendable balance and no maturation credit to open a channel".into());
        }
        id = c
            .open_channel(operator, wei(amount), wei(credit))
            .map_err(|e| e.to_string())?;
        funded = true;
    }
    let mut info = c.channel_of(id).map_err(|e| e.to_string())?;
    let used = spent(&info, ledger.get(&id));
    let top_up = deposit.min(spendable);
    if !funded && micro(info.locked_wei).saturating_sub(used) < deposit / 4 && top_up > 0 {
        c.top_up_channel(id, wei(top_up))
            .map_err(|e| e.to_string())?;
        info = c.channel_of(id).map_err(|e| e.to_string())?;
        funded = true;
    }
    Ok(Opened { id, info, funded })
}

/// Info: (20261219 - Luphia) 已簽出的累計：本機紀錄與鏈上已兌付取大。
pub fn spent(info: &ChannelInfo, rec: Option<&(MicroNanite, MicroNanite)>) -> MicroNanite {
    micro(info.redeemed_wei).max(rec.map(|r| r.0).unwrap_or(0))
}

/// Info: (20261219 - Luphia) 給推論池用的通道（押金 = 鏈上鎖住的總額，從已簽出的累計接著簽）。
pub fn channel(o: &Opened, ledger: &Ledger, sign: VoucherSigner) -> Channel {
    let rec = ledger.get(&o.id);
    Channel::open(o.id.to_string(), micro(o.info.locked_wei))
        .with_signer(sign)
        .resume(spent(&o.info, rec), rec.map(|r| r.1).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(locked: MicroNanite, redeemed: MicroNanite) -> ChannelInfo {
        ChannelInfo {
            payer: [1; 20],
            operator: [2; 20],
            locked_wei: wei(locked),
            redeemed_wei: wei(redeemed),
            credit_wei: 0,
            status: 1,
        }
    }

    #[test]
    fn the_deposit_uses_balance_first_then_maturation_credit() {
        // Info: (20261219 - Luphia) 餘額夠：不預支
        assert_eq!(funding(1_000_000, 5_000_000, 9_000_000), (1_000_000, 0));
        // Info: (20261219 - Luphia) 餘額 0 出生：全用預支
        assert_eq!(funding(1_000_000, 0, 9_000_000), (0, 1_000_000));
        // Info: (20261219 - Luphia) 各出一部分；預支額度不夠時通道小一點
        assert_eq!(funding(1_000_000, 300_000, 500_000), (300_000, 500_000));
        assert_eq!(funding(1_000_000, 0, 0), (0, 0));
    }

    #[test]
    fn signing_records_the_cumulative_and_recovers_the_payer() {
        let dir = std::env::temp_dir().join(format!("borg-ch-{}", std::process::id()));
        let ledger = ledger_path(&dir);
        let key = SigningKey::from_slice(&[7; 32]).unwrap();
        let v = Voucher {
            channel: "3".into(),
            seq: 1,
            cumulative: 500,
            collective: 100,
            sig: String::new(),
        };
        let s = sign(&key, 28222, &ledger, &v).unwrap();
        assert_eq!(s.len(), 2 + 130);
        // Info: (20261219 - Luphia) 舊的累計不會蓋掉新的
        sign(
            &key,
            28222,
            &ledger,
            &Voucher {
                cumulative: 200,
                collective: 0,
                ..v.clone()
            },
        )
        .unwrap();
        let l = load_ledger(&ledger);
        assert_eq!(l.get(&3), Some(&(500, 100)));
        // Info: (20261219 - Luphia) 重新啟動：從本機紀錄與鏈上已兌付取大
        let o = Opened {
            id: 3,
            info: info(10_000, 300),
            funded: false,
        };
        let mut ch = channel(&o, &l, signer(key, 28222, ledger.clone()));
        assert_eq!(ch.remaining(), 9_500);
        let v2 = ch.charge(borg_types::Hash32([9; 32]), 10, false).unwrap();
        assert_eq!(v2.cumulative, 510);
        assert_eq!(v2.collective, 100);
        assert!(!v2.sig.is_empty());
        assert_eq!(spent(&info(10_000, 900), l.get(&3)), 900);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
