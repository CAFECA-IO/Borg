//! Info: (20261219 - Luphia)
//! 卡關階梯（PLAN §6.1）：規則監控觸發時，依序 重新規劃 → 查 knowledge → 搜尋 Vinculum 套件 → 去識別化
//! 發問 → `ask_remote` → 委託 → 停止任務。
//!
//! Kernel 依任務已經做過的動作算出「下一階」放進上下文標頭（不呼叫模型；要不要往下由進度評估的 V 比較
//! 決定）。這個版本還沒有的階（Hive 搜尋與發問等 Hive，委託在 M6）略過。

/// Info: (20261219 - Luphia) 一階。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rung {
    Replan,
    Knowledge,
    HiveSearch,
    Ask,
    AskRemote,
    Commission,
    Stop,
}

pub const ALL: [Rung; 7] = [
    Rung::Replan,
    Rung::Knowledge,
    Rung::HiveSearch,
    Rung::Ask,
    Rung::AskRemote,
    Rung::Commission,
    Rung::Stop,
];

/// Info: (20261219 - Luphia) 這個版本能用的階。
pub const AVAILABLE: [Rung; 4] = [Rung::Replan, Rung::Knowledge, Rung::AskRemote, Rung::Stop];

impl Rung {
    pub fn advice(self) -> &'static str {
        match self {
            Rung::Replan => "重新規劃：以 pivot 寫下事實、走不通的路與新的方向",
            Rung::Knowledge => "查 knowledge：recall、tool find，或讀 knowledge/ 裡相關的頁",
            Rung::HiveSearch => "搜尋 Vinculum 的知識套件（hive.search）",
            Rung::Ask => "去識別化發問：寫成最小重現（錯誤訊息、版本、與主人資料無關的重現步驟），先過隱私掃描",
            Rung::AskRemote => "以 ask_remote 問 Collective 模型（寫成最小重現，先過隱私掃描）",
            Rung::Commission => "發委託給其他 Borg",
            Rung::Stop => "判斷無法完成：以 abandon 交接（理由、試過的方法、建議的下一步）",
        }
    }

    /// Info: (20261219 - Luphia) 動作（JSON 文字）是不是在這一階。
    fn tried_by(self, action: &str) -> bool {
        let a = action.replace(' ', "");
        let is = |name: &str| a.contains(&format!("\"action\":\"{name}\""));
        match self {
            Rung::Replan => is("pivot"),
            Rung::Knowledge => {
                is("recall") || a.contains("knowledge/") || a.contains("\"tool\",\"find\"")
            }
            Rung::HiveSearch => a.contains("hive.search") || a.contains("\"hive\",\"search\""),
            Rung::Ask => is("ask"),
            Rung::AskRemote => is("ask_remote"),
            Rung::Commission => is("commission"),
            Rung::Stop => is("abandon"),
        }
    }
}

/// Info: (20261219 - Luphia) 下一階：能用的階中，還沒試過的第一個（都試過就是停止）。`actions` 是任務做過的動作。
pub fn next_rung(actions: &[&str], available: &[Rung]) -> Rung {
    ALL.iter()
        .copied()
        .filter(|r| available.contains(r))
        .find(|r| !actions.iter().any(|a| r.tried_by(a)))
        .unwrap_or(Rung::Stop)
}

/// Info: (20261219 - Luphia) 上下文標頭的一行。
pub fn header(next: Rung) -> String {
    format!("卡關的下一步：{}。", next.advice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn climbs_the_available_rungs_in_order() {
        let none: Vec<&str> = vec![];
        assert_eq!(next_rung(&none, &AVAILABLE), Rung::Replan);
        let a = [r#"{"action":"pivot","facts":[],"dead_ends":[],"next":[]}"#];
        assert_eq!(next_rung(&a, &AVAILABLE), Rung::Knowledge);
        let b = [
            a[0],
            r#"{"action":"run","argv":["cat","knowledge/rust/borrow.md"]}"#,
        ];
        assert_eq!(next_rung(&b, &AVAILABLE), Rung::AskRemote);
        // Info: (20261219 - Luphia) 沒有 ask_remote 時（例如連不上 Collective）：查過 knowledge 之後就是停止
        assert_eq!(
            next_rung(&b, &[Rung::Replan, Rung::Knowledge, Rung::Stop]),
            Rung::Stop
        );
        assert!(header(Rung::Knowledge).contains("recall"));
    }
}
