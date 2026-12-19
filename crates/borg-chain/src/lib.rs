//! Info: (20261219 - Luphia)
//! BorgChain的介面層（PLAN §7.1、CHAIN.md）。
//!
//! [`Chain`] 介面、[`MockChain`]（模擬鏈，單元測試用）與 [`RpcChain`]（BorgChain節點，C1 起的開發鏈；
//! `docs/design/CHAIN-C0.md` §7）。
//! 模擬鏈實作 drone 在 M1 需要的部分：帳戶、餘額、轉帳、交易冪等鍵（`tx.idem_ttl` 30 天內重複的鍵
//! 不再執行、回傳第一次的結果）、`DirectiveRegistry`（版本單調遞增、主人指令只接受帳戶登錄上的現任主人）、
//! 事件日誌錨定。第二部分（再生、身份獎勵、陪審、委託、雇用）在 M6。

pub mod eth;
pub mod rpc;

pub use rpc::RpcChain;

use borg_types::{Hash32, MicroNanite};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 交易冪等鍵的保留時間（CHAIN.md `tx.idem_ttl`）。
pub const IDEM_TTL_S: u64 = 30 * 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectiveKind {
    Platform,
    Owner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TxKind {
    /// Info: (20261219 - Luphia) 平台登記一個 drone 帳戶（M1 以平台交易代替主人身分憑證的自動登記）。
    Register {
        account: String,
        owner: Option<String>,
    },
    Mint {
        to: String,
        amount: MicroNanite,
    },
    Transfer {
        to: String,
        amount: MicroNanite,
    },
    PublishDirective {
        kind: DirectiveKind,
        drone: Option<String>,
        version: u32,
        text: String,
    },
    RevokeDirective {
        kind: DirectiveKind,
        drone: Option<String>,
    },
    /// Info: (20261219 - Luphia) 事件日誌的雜湊錨定（PLAN §10.4）。
    Anchor {
        head: Hash32,
        events: u64,
    },
    /// Info: (20261219 - Luphia) drone 以主人身分憑證登記自己（CHAIN.md §4.3；開發鏈 C1 起）。`credential` 是發行者簽章（hex）。
    RegisterSelf {
        owner: Option<String>,
        nullifier: Hash32,
        credential: String,
        node_id: String,
    },
    /// Info: (20261219 - Luphia)
    /// 無主的 drone 以配對得到的第 2 版憑證綁定主人（`claimOwner`，配對第二步）。`credential` 是 73 個
    /// 位元組的 hex：發行者簽章，接著 8 個位元組的到期區塊。
    ClaimOwner {
        owner: String,
        nullifier: Hash32,
        credential: String,
    },
    /// Info: (20261219 - Luphia) 讀到有效的平台指令後啟動：開始心跳與成熟期（CHAIN.md §4.8）。
    Activate,
    /// Info: (20261219 - Luphia)
    /// 平台改派 drone 的主人（`new_owner = None` 表示成為無主 drone）。舊主人的控制權與主人指令立即失效
    /// （PLAN §10.5）。開發鏈需要新主人的身分憑證（`credential`，發行者簽章 hex）。
    ReassignOwner {
        drone: String,
        new_owner: Option<String>,
        nullifier: Hash32,
        credential: String,
    },
    /// Info: (20261219 - Luphia) 把主人設為控制者（`None` 取消）。協定只接受登錄上的現任主人。
    SetController {
        controller: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tx {
    pub from: String,
    pub idem_key: Hash32,
    pub kind: TxKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub block: u64,
    pub ok: bool,
    pub detail: String,
    /// Info: (20261219 - Luphia) 這是重送：回傳的是第一次的結果，沒有再執行。
    #[serde(default)]
    pub duplicate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectiveRecord {
    pub version: u32,
    pub text: String,
    pub block: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub balance: MicroNanite,
    pub owner: Option<String>,
    pub last_anchor: Option<(Hash32, u64)>,
}

/// Info: (20261219 - Luphia) 生命狀態（PLAN §5；CHAIN.md §4.6、§4.8）：生存監視器的輸入。金額都是 micro-nanite。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Life {
    pub balance: MicroNanite,
    pub debt: MicroNanite,
    /// Info: (20261219 - Luphia) 轉出下限（成熟期與之後的遞減期）。
    pub floor: MicroNanite,
    /// Info: (20261219 - Luphia) 協定的狀態：1 已登記、2 存活、3 死亡、4 凍結。
    pub status: u8,
    pub activated_epoch: u64,
    pub epoch: u64,
    /// Info: (20261219 - Luphia) 每期的區塊數。
    pub epoch_slots: u64,
    pub height: u64,
    pub regen_fee: MicroNanite,
    /// Info: (20261219 - Luphia) 成熟期（期數）。
    pub maturation: u64,
    /// Info: (20261219 - Luphia) 這一期已認領的得分（半分）與門檻（半分）。
    pub score_half: u64,
    pub score_needed_half: u64,
    /// Info: (20261219 - Luphia) 連續未達標的期數。
    pub missed: u64,
    /// Info: (20261219 - Luphia) 成熟期預支還能用的額度。
    pub credit_available: MicroNanite,
    pub good_standing: bool,
    /// Info: (20261219 - Luphia)
    /// 主人（控制者）累計撥入與提領的金額（PLAN §7.5：財務反思把這些記為撥款／提領，不算 drone 自己的盈虧）。
    /// 鏈沒有提供時是 0。
    #[serde(default)]
    pub funded: MicroNanite,
    #[serde(default)]
    pub withdrawn: MicroNanite,
}

impl Life {
    /// Info: (20261219 - Luphia) 這一期還剩幾個區塊。
    pub fn blocks_left(&self) -> u64 {
        if self.epoch_slots == 0 {
            return 0;
        }
        // Info: (20261219 - Luphia) 第 e 期是區塊 e·slots+1 … (e+1)·slots
        ((self.epoch + 1) * self.epoch_slots).saturating_sub(self.height)
    }

    /// Info: (20261219 - Luphia) 還在成熟期。
    pub fn maturing(&self) -> bool {
        self.epoch.saturating_sub(self.activated_epoch) < self.maturation
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ChainError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("state: {0}")]
    State(String),
}

/// Info: (20261219 - Luphia) drone 對鏈的需求。
pub trait Chain: Send {
    fn height(&self) -> u64;
    fn account(&self, addr: &str) -> Option<Account>;
    /// Info: (20261219 - Luphia) 送出交易。同一個冪等鍵在保留期內只執行一次，重送時回傳第一次的收據（`duplicate = true`）。
    fn submit(&mut self, tx: Tx, now_s: u64) -> Result<Receipt, ChainError>;
    /// Info: (20261219 - Luphia)
    /// `DirectiveRegistry.current(kind, drone)`。`Ok(None)` 表示鏈上沒有；連不上節點時回傳錯誤，
    /// 呼叫者依已同步的指令繼續運行（PLAN §10.5「節點落後」）。
    fn directive(
        &self,
        kind: DirectiveKind,
        drone: Option<&str>,
    ) -> Result<Option<DirectiveRecord>, ChainError>;
    /// Info: (20261219 - Luphia) 生命狀態；鏈沒有經濟模組（模擬鏈預設）時 `Ok(None)`。
    fn life(&self, _addr: &str) -> Result<Option<Life>, ChainError> {
        Ok(None)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    height: u64,
    platform: String,
    accounts: BTreeMap<String, Account>,
    directives: BTreeMap<String, DirectiveRecord>,
    /// Info: (20261219 - Luphia) 測試設定的生命狀態（餘額以帳戶為準）。
    #[serde(default)]
    life: BTreeMap<String, Life>,
    /// Info: (20261219 - Luphia) 撤銷後保留最後的版本號，新版本不能比它小。
    last_version: BTreeMap<String, u32>,
    idem: BTreeMap<String, (Receipt, u64)>,
}

/// Info: (20261219 - Luphia) 模擬鏈：每筆交易一個區塊；可選擇存成 JSON 檔（每筆交易後寫入）。
pub struct MockChain {
    s: State,
    path: Option<PathBuf>,
}

fn dkey(kind: DirectiveKind, drone: Option<&str>) -> String {
    match kind {
        DirectiveKind::Platform => "platform".into(),
        DirectiveKind::Owner => format!("owner:{}", drone.unwrap_or("")),
    }
}

impl MockChain {
    /// Info: (20261219 - Luphia) `platform` 是平台地址：只有它能發布平台指令、登記帳戶與鑄幣。
    pub fn new(platform: impl Into<String>) -> MockChain {
        MockChain {
            s: State {
                platform: platform.into(),
                ..State::default()
            },
            path: None,
        }
    }

    /// Info: (20261219 - Luphia) 開啟（不存在就建立）一個存成檔案的模擬鏈。
    pub fn open(
        path: impl AsRef<Path>,
        platform: impl Into<String>,
    ) -> Result<MockChain, ChainError> {
        let path = path.as_ref().to_path_buf();
        let s = if path.exists() {
            serde_json::from_slice(&std::fs::read(&path)?)
                .map_err(|e| ChainError::State(e.to_string()))?
        } else {
            State {
                platform: platform.into(),
                ..State::default()
            }
        };
        Ok(MockChain {
            s,
            path: Some(path),
        })
    }

    fn save(&self) -> Result<(), ChainError> {
        if let Some(p) = &self.path {
            let tmp = p.with_extension("tmp");
            std::fs::write(
                &tmp,
                serde_json::to_vec_pretty(&self.s).map_err(|e| ChainError::State(e.to_string()))?,
            )?;
            std::fs::rename(tmp, p)?;
        }
        Ok(())
    }

    fn apply(&mut self, tx: &Tx) -> Result<String, String> {
        let platform = tx.from == self.s.platform;
        match &tx.kind {
            TxKind::Register { account, owner } => {
                if !platform {
                    return Err("only the platform registers accounts in the mock chain".into());
                }
                if self.s.accounts.contains_key(account) {
                    return Err("account exists".into());
                }
                self.s.accounts.insert(
                    account.clone(),
                    Account {
                        owner: owner.clone(),
                        ..Account::default()
                    },
                );
                Ok(format!("registered {account}"))
            }
            TxKind::Mint { to, amount } => {
                if !platform {
                    return Err("only the platform mints".into());
                }
                self.s.accounts.entry(to.clone()).or_default().balance += amount;
                Ok(format!("minted {amount} to {to}"))
            }
            TxKind::Transfer { to, amount } => {
                let from = self.s.accounts.get_mut(&tx.from).ok_or("unknown sender")?;
                if from.balance < *amount {
                    return Err(format!("insufficient balance: {} < {amount}", from.balance));
                }
                from.balance -= amount;
                self.s.accounts.entry(to.clone()).or_default().balance += amount;
                Ok(format!("transferred {amount} to {to}"))
            }
            TxKind::PublishDirective {
                kind,
                drone,
                version,
                text,
            } => {
                match kind {
                    DirectiveKind::Platform if !platform => {
                        return Err("only the platform publishes it".into())
                    }
                    DirectiveKind::Owner => {
                        let d = drone.as_deref().ok_or("owner directive needs a drone")?;
                        let owner = self.s.accounts.get(d).and_then(|a| a.owner.clone());
                        if owner.as_deref() != Some(tx.from.as_str()) {
                            return Err(
                                "only the current owner publishes the owner directive".into()
                            );
                        }
                    }
                    _ => {}
                }
                let k = dkey(*kind, drone.as_deref());
                let last = self.s.last_version.get(&k).copied().unwrap_or(0);
                if *version <= last {
                    return Err(format!("version {version} is not newer than {last}"));
                }
                self.s.last_version.insert(k.clone(), *version);
                self.s.directives.insert(
                    k,
                    DirectiveRecord {
                        version: *version,
                        text: text.clone(),
                        block: self.s.height + 1,
                    },
                );
                Ok(format!("published {kind:?} v{version}"))
            }
            TxKind::RevokeDirective { kind, drone } => {
                let allowed = match kind {
                    DirectiveKind::Platform => platform,
                    DirectiveKind::Owner => {
                        platform
                            || drone
                                .as_deref()
                                .and_then(|d| self.s.accounts.get(d))
                                .and_then(|a| a.owner.as_deref())
                                == Some(tx.from.as_str())
                    }
                };
                if !allowed {
                    return Err("not allowed to revoke".into());
                }
                self.s.directives.remove(&dkey(*kind, drone.as_deref()));
                Ok("revoked".into())
            }
            TxKind::Anchor { head, events } => {
                let a = self.s.accounts.get_mut(&tx.from).ok_or("unknown account")?;
                a.last_anchor = Some((*head, *events));
                Ok(format!("anchored {events} events"))
            }
            TxKind::RegisterSelf { owner, .. } => {
                if self.s.accounts.contains_key(&tx.from) {
                    return Err("account exists".into());
                }
                self.s.accounts.insert(
                    tx.from.clone(),
                    Account {
                        owner: owner.clone(),
                        ..Account::default()
                    },
                );
                Ok(format!("registered {}", tx.from))
            }
            TxKind::ClaimOwner { owner, .. } => {
                let a = self.s.accounts.get_mut(&tx.from).ok_or("unknown account")?;
                if a.owner.is_some() {
                    return Err("the drone already has an owner".into());
                }
                a.owner = Some(owner.clone());
                Ok(format!("owner {owner}"))
            }
            TxKind::Activate => {
                self.s.accounts.get(&tx.from).ok_or("unknown account")?;
                if !self.s.directives.contains_key("platform") {
                    return Err("no valid platform directive".into());
                }
                Ok("activated".into())
            }
            TxKind::ReassignOwner {
                drone, new_owner, ..
            } => {
                if !platform {
                    return Err("only the platform reassigns owners".into());
                }
                let a = self.s.accounts.get_mut(drone).ok_or("unknown account")?;
                a.owner = new_owner.clone();
                // Info: (20261219 - Luphia) 舊主人的主人指令作廢
                self.s
                    .directives
                    .remove(&dkey(DirectiveKind::Owner, Some(drone)));
                Ok(format!("owner of {drone} reassigned"))
            }
            TxKind::SetController { controller } => {
                let a = self.s.accounts.get(&tx.from).ok_or("unknown account")?;
                if controller.is_some() && controller != &a.owner {
                    return Err("only the current owner can be the controller".into());
                }
                Ok("controller set".into())
            }
        }
    }
}

impl MockChain {
    /// Info: (20261219 - Luphia) 測試用：設定一個帳戶的生命狀態（餘額另以帳戶為準）。
    pub fn set_life(&mut self, addr: &str, life: Life) {
        self.s.life.insert(addr.to_owned(), life);
    }
}

impl Chain for MockChain {
    fn height(&self) -> u64 {
        self.s.height
    }

    fn life(&self, addr: &str) -> Result<Option<Life>, ChainError> {
        Ok(self.s.life.get(addr).map(|l| Life {
            balance: self.s.accounts.get(addr).map_or(l.balance, |a| a.balance),
            ..l.clone()
        }))
    }

    fn account(&self, addr: &str) -> Option<Account> {
        self.s.accounts.get(addr).cloned()
    }

    fn submit(&mut self, tx: Tx, now_s: u64) -> Result<Receipt, ChainError> {
        self.s
            .idem
            .retain(|_, (_, t)| now_s.saturating_sub(*t) < IDEM_TTL_S);
        let k = format!("{}:{}", tx.from, tx.idem_key.to_hex());
        if let Some((r, _)) = self.s.idem.get(&k) {
            return Ok(Receipt {
                duplicate: true,
                ..r.clone()
            });
        }
        let result = self.apply(&tx);
        self.s.height += 1;
        let r = Receipt {
            block: self.s.height,
            ok: result.is_ok(),
            detail: result.unwrap_or_else(|e| e),
            duplicate: false,
        };
        self.s.idem.insert(k, (r.clone(), now_s));
        self.save()?;
        Ok(r)
    }

    fn directive(
        &self,
        kind: DirectiveKind,
        drone: Option<&str>,
    ) -> Result<Option<DirectiveRecord>, ChainError> {
        Ok(self.s.directives.get(&dkey(kind, drone)).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_types::{sha256, NANITE};

    fn tx(from: &str, key: &str, kind: TxKind) -> Tx {
        Tx {
            from: from.into(),
            idem_key: sha256(key.as_bytes()),
            kind,
        }
    }

    fn setup() -> MockChain {
        let mut c = MockChain::new("platform");
        for (k, t) in [
            (
                "r1",
                TxKind::Register {
                    account: "drone-1".into(),
                    owner: Some("alice".into()),
                },
            ),
            (
                "m1",
                TxKind::Mint {
                    to: "drone-1".into(),
                    amount: 100 * NANITE,
                },
            ),
        ] {
            assert!(c.submit(tx("platform", k, t), 0).unwrap().ok);
        }
        c
    }

    #[test]
    fn transfers_are_idempotent_within_ttl() {
        let mut c = setup();
        let t = tx(
            "drone-1",
            "pay-1",
            TxKind::Transfer {
                to: "bob".into(),
                amount: 10 * NANITE,
            },
        );
        let r1 = c.submit(t.clone(), 100).unwrap();
        let r2 = c.submit(t.clone(), 200).unwrap();
        assert!(r1.ok && !r1.duplicate);
        assert!(r2.duplicate && r2.block == r1.block);
        assert_eq!(c.account("drone-1").unwrap().balance, 90 * NANITE);
        // Info: (20261219 - Luphia) 保留期過後同一個鍵視為新交易
        let r3 = c.submit(t, 100 + IDEM_TTL_S).unwrap();
        assert!(!r3.duplicate);
        assert_eq!(c.account("drone-1").unwrap().balance, 80 * NANITE);
    }

    #[test]
    fn insufficient_balance_fails_without_effect() {
        let mut c = setup();
        let r = c
            .submit(
                tx(
                    "drone-1",
                    "big",
                    TxKind::Transfer {
                        to: "bob".into(),
                        amount: 1000 * NANITE,
                    },
                ),
                1,
            )
            .unwrap();
        assert!(!r.ok);
        assert_eq!(c.account("drone-1").unwrap().balance, 100 * NANITE);
    }

    #[test]
    fn directive_registry_rules() {
        let mut c = setup();
        let publish = |kind, drone: Option<&str>, version, text: &str| TxKind::PublishDirective {
            kind,
            drone: drone.map(str::to_owned),
            version,
            text: text.into(),
        };
        assert!(
            !c.submit(
                tx(
                    "mallory",
                    "p0",
                    publish(DirectiveKind::Platform, None, 1, "x")
                ),
                1
            )
            .unwrap()
            .ok
        );
        assert!(
            c.submit(
                tx(
                    "platform",
                    "p1",
                    publish(DirectiveKind::Platform, None, 1, "v1")
                ),
                1
            )
            .unwrap()
            .ok
        );
        assert!(
            !c.submit(
                tx(
                    "platform",
                    "p2",
                    publish(DirectiveKind::Platform, None, 1, "again")
                ),
                1
            )
            .unwrap()
            .ok
        );
        assert!(
            c.submit(
                tx(
                    "platform",
                    "p3",
                    publish(DirectiveKind::Platform, None, 2, "v2")
                ),
                1
            )
            .unwrap()
            .ok
        );
        assert_eq!(
            c.directive(DirectiveKind::Platform, None)
                .unwrap()
                .unwrap()
                .text,
            "v2"
        );
        // Info: (20261219 - Luphia) 主人指令：只接受帳戶登錄上的現任主人
        assert!(
            !c.submit(
                tx(
                    "bob",
                    "o0",
                    publish(DirectiveKind::Owner, Some("drone-1"), 1, "x")
                ),
                1
            )
            .unwrap()
            .ok
        );
        assert!(
            c.submit(
                tx(
                    "alice",
                    "o1",
                    publish(DirectiveKind::Owner, Some("drone-1"), 1, "mine")
                ),
                1
            )
            .unwrap()
            .ok
        );
        assert_eq!(
            c.directive(DirectiveKind::Owner, Some("drone-1"))
                .unwrap()
                .unwrap()
                .text,
            "mine"
        );
        // Info: (20261219 - Luphia) 撤銷後沒有有效指令；之後不能用舊版本號重新發布
        assert!(
            c.submit(
                tx(
                    "platform",
                    "rv",
                    TxKind::RevokeDirective {
                        kind: DirectiveKind::Platform,
                        drone: None
                    }
                ),
                2
            )
            .unwrap()
            .ok
        );
        assert!(c
            .directive(DirectiveKind::Platform, None)
            .unwrap()
            .is_none());
        assert!(
            !c.submit(
                tx(
                    "platform",
                    "p4",
                    publish(DirectiveKind::Platform, None, 2, "old")
                ),
                2
            )
            .unwrap()
            .ok
        );
    }

    #[test]
    fn persists_to_file() {
        let p = std::env::temp_dir().join(format!("borg-chain-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        {
            let mut c = MockChain::open(&p, "platform").unwrap();
            c.submit(
                tx(
                    "platform",
                    "m",
                    TxKind::Mint {
                        to: "d".into(),
                        amount: 5,
                    },
                ),
                0,
            )
            .unwrap();
        }
        let mut c = MockChain::open(&p, "ignored").unwrap();
        assert_eq!(c.account("d").unwrap().balance, 5);
        assert!(
            c.submit(
                tx(
                    "platform",
                    "m",
                    TxKind::Mint {
                        to: "d".into(),
                        amount: 5
                    }
                ),
                1
            )
            .unwrap()
            .duplicate
        );
        let _ = std::fs::remove_file(&p);
    }
}
