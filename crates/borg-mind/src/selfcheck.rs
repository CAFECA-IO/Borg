//! Info: (20261219 - Luphia)
//! 任務自檢（PLAN §6.1「任務自檢」，v0.54）。
//!
//! - [`Monitor`]：Kernel 每一步的規則監控，不呼叫模型、不花錢。
//! - [`Calibration`]：以這個 drone 過去「評估機率對實際結果」的紀錄修正成功機率。
//! - [`decide`]：由 Kernel（不是模型）比較繼續、轉向、求助與放棄的價值。

use borg_types::Hash32;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Info: (20261219 - Luphia) 規則監控的門檻。`stall_steps` 與 `volatile` 來自 playbook 的 frontmatter。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorConfig {
    /// Info: (20261219 - Luphia) 距離最後一次完成子目標的步數達到這個值就觸發。
    pub stall_steps: u32,
    /// Info: (20261219 - Luphia) 同一個動作或同一個錯誤出現這麼多次就觸發。
    pub repeat_limit: u32,
    /// Info: (20261219 - Luphia) 已用預算比例 − 進度比例超過這個值就觸發。
    pub burn_gap: f64,
    /// Info: (20261219 - Luphia) 單一步驟的逾時（秒）。
    pub step_timeout_s: u64,
    /// Info: (20261219 - Luphia) 外部狀態會變的任務（委託溝通、市場、別人的系統）：門檻減半。
    pub volatile: bool,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        MonitorConfig {
            stall_steps: 8,
            repeat_limit: 3,
            burn_gap: 0.30,
            step_timeout_s: 600,
            volatile: false,
        }
    }
}

impl MonitorConfig {
    fn effective_stall(&self) -> u32 {
        if self.volatile {
            (self.stall_steps / 2).max(2)
        } else {
            self.stall_steps
        }
    }
}

/// Info: (20261219 - Luphia) 一步的觀察。
#[derive(Clone, Debug, Default)]
pub struct StepObservation {
    /// Info: (20261219 - Luphia) 正規化後的動作雜湊。
    pub action: Option<Hash32>,
    /// Info: (20261219 - Luphia) 錯誤的正規化特徵（例如錯誤碼加訊息的雜湊），沒有錯誤時為 None。
    pub error: Option<Hash32>,
    /// Info: (20261219 - Luphia) 這一步完成了一個新的子目標（playbook 步驟的完成條件成立）。
    pub completed_subgoal: bool,
    /// Info: (20261219 - Luphia) 已用預算比例（步數、nanite、推論花費三者取最大），0–1。
    pub spent_frac: f64,
    /// Info: (20261219 - Luphia) 這一步花的秒數。
    pub elapsed_s: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "signal", rename_all = "snake_case")]
pub enum Signal {
    Stalled { steps_since_progress: u32 },
    RepeatedAction { count: u32 },
    RepeatedError { count: u32 },
    BurningTooFast { spent_pct: u32, progress_pct: u32 },
    Timeout { elapsed_s: u64 },
}

/// Info: (20261219 - Luphia) 規則監控。
#[derive(Clone, Debug)]
pub struct Monitor {
    cfg: MonitorConfig,
    total_subgoals: u32,
    done_subgoals: u32,
    steps_since_progress: u32,
    actions: HashMap<Hash32, u32>,
    errors: HashMap<Hash32, u32>,
}

impl Monitor {
    pub fn new(cfg: MonitorConfig, total_subgoals: u32) -> Monitor {
        Monitor {
            cfg,
            total_subgoals: total_subgoals.max(1),
            done_subgoals: 0,
            steps_since_progress: 0,
            actions: HashMap::new(),
            errors: HashMap::new(),
        }
    }

    /// Info: (20261219 - Luphia) 進度 = 已完成的子目標比例。
    pub fn progress(&self) -> f64 {
        f64::from(self.done_subgoals) / f64::from(self.total_subgoals)
    }

    pub fn subgoals(&self) -> (u32, u32) {
        (self.done_subgoals, self.total_subgoals)
    }

    /// Info: (20261219 - Luphia) 記錄一步，回傳這一步觸發的訊號（可能多個）。
    pub fn observe(&mut self, obs: &StepObservation) -> Vec<Signal> {
        let mut out = Vec::new();
        if obs.completed_subgoal {
            self.done_subgoals = (self.done_subgoals + 1).min(self.total_subgoals);
            self.steps_since_progress = 0;
            // Info: (20261219 - Luphia) 有進展時清掉重複計數：同一個動作在不同階段重複是正常的
            self.actions.clear();
            self.errors.clear();
        } else {
            self.steps_since_progress += 1;
        }
        if self.steps_since_progress >= self.cfg.effective_stall() {
            out.push(Signal::Stalled {
                steps_since_progress: self.steps_since_progress,
            });
        }
        if let Some(a) = obs.action {
            let c = self.actions.entry(a).or_insert(0);
            *c += 1;
            if *c >= self.cfg.repeat_limit {
                out.push(Signal::RepeatedAction { count: *c });
            }
        }
        if let Some(e) = obs.error {
            let c = self.errors.entry(e).or_insert(0);
            *c += 1;
            if *c >= self.cfg.repeat_limit {
                out.push(Signal::RepeatedError { count: *c });
            }
        }
        let progress = self.progress();
        if obs.spent_frac - progress > self.cfg.burn_gap {
            out.push(Signal::BurningTooFast {
                spent_pct: (obs.spent_frac * 100.0).round() as u32,
                progress_pct: (progress * 100.0).round() as u32,
            });
        }
        if obs.elapsed_s > self.cfg.step_timeout_s {
            out.push(Signal::Timeout {
                elapsed_s: obs.elapsed_s,
            });
        }
        out
    }

    /// Info: (20261219 - Luphia) 需要付費做進度評估嗎？規則訊號觸發，或剛完成一個子目標時。
    pub fn wants_assessment(signals: &[Signal], obs: &StepObservation) -> bool {
        !signals.is_empty() || obs.completed_subgoal
    }

    /// Info: (20261219 - Luphia) 上下文標頭的預算與進度行（PLAN §6.1「預算與進度行」）。
    pub fn header_line(&self, steps: (u32, u32), nanite: (u64, u64), infer: u64) -> String {
        format!(
            "預算：步數 {}/{}、nanite {}/{}（micro）、推論 {}（micro）；進度：子目標 {}/{}",
            steps.0, steps.1, nanite.0, nanite.1, infer, self.done_subgoals, self.total_subgoals
        )
    }
}

/// Info: (20261219 - Luphia) 機率的校準：以過去的（預估, 結果）對帳。紀錄不足時打折。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Calibration {
    records: Vec<(f64, bool)>,
}

/// Info: (20261219 - Luphia) 紀錄少於這個數量時，成功機率乘以 [`SPARSE_DISCOUNT`]。
pub const MIN_RECORDS: usize = 20;
pub const SPARSE_DISCOUNT: f64 = 0.8;

impl Calibration {
    pub fn record(&mut self, predicted: f64, succeeded: bool) {
        self.records.push((predicted.clamp(0.0, 1.0), succeeded));
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Info: (20261219 - Luphia) 修正後的成功機率。紀錄足夠時，取預估值附近（±0.1）紀錄的實際成功率；附近的紀錄太少時取全體的比值修正。
    pub fn adjust(&self, p: f64) -> f64 {
        let p = p.clamp(0.0, 1.0);
        if self.records.len() < MIN_RECORDS {
            return p * SPARSE_DISCOUNT;
        }
        let near: Vec<_> = self
            .records
            .iter()
            .filter(|(q, _)| (q - p).abs() <= 0.1)
            .collect();
        if near.len() >= 5 {
            let hits = near.iter().filter(|(_, ok)| *ok).count();
            return hits as f64 / near.len() as f64;
        }
        let mean_pred: f64 =
            self.records.iter().map(|(q, _)| q).sum::<f64>() / self.records.len() as f64;
        let mean_hit =
            self.records.iter().filter(|(_, ok)| *ok).count() as f64 / self.records.len() as f64;
        if mean_pred <= 0.0 {
            return p;
        }
        (p * mean_hit / mean_pred).clamp(0.0, 1.0)
    }
}

/// Info: (20261219 - Luphia) 比較用的估計值（micro-nanite 與 0–1 的機率）。
#[derive(Clone, Copy, Debug, Default)]
pub struct DecisionInput {
    /// Info: (20261219 - Luphia) 任務完成的價值（報酬或主人交辦的估值）。
    pub value: f64,
    /// Info: (20261219 - Luphia) 進度評估回報的「剩下全部完成」的機率（校準前）。
    pub p_continue: f64,
    pub remaining_cost: f64,
    /// Info: (20261219 - Luphia) 換方法後完成的機率（校準前）與轉向的花費（含壓縮後的重新規劃）。
    pub p_pivot: f64,
    pub pivot_cost: f64,
    /// Info: (20261219 - Luphia) 求助或委託的期望值（依卡關階梯計算），沒有可用的就是 None。
    pub help_ev: Option<f64>,
    /// Info: (20261219 - Luphia) 放棄的違約成本（保證金、雇主的爭議）。
    pub abandon_cost: f64,
    /// Info: (20261219 - Luphia) 交接包的價值（別人接手的機會）。
    pub handoff_value: f64,
    /// Info: (20261219 - Luphia) 必須放棄的條件成立（無法排除負面後果、缺少資訊且無法取得、能力超出且委託不划算）。
    pub must_abandon: bool,
    /// Info: (20261219 - Luphia) 有明顯可行的下一步。
    pub has_viable_next_step: bool,
    /// Info: (20261219 - Luphia) 主人交辦的任務：放棄前先交接給主人確認。
    pub owner_task: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Continue,
    Pivot,
    Help,
    Abandon,
    /// Info: (20261219 - Luphia) 主人交辦的任務：先交接給主人確認是否放棄。
    AskOwnerToAbandon,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub choice: Choice,
    pub v_continue: f64,
    pub v_pivot: f64,
    pub v_help: Option<f64>,
    pub v_abandon: f64,
}

/// Info: (20261219 - Luphia) 由 Kernel 比較四個選項的價值。同分時依序偏好：繼續 > 轉向 > 求助 > 放棄。
pub fn decide(input: &DecisionInput, cal: &Calibration) -> Decision {
    let pc = cal.adjust(input.p_continue);
    let pp = cal.adjust(input.p_pivot);
    let v_continue = pc * input.value - input.remaining_cost;
    let v_pivot = pp * input.value - input.pivot_cost;
    let v_help = input.help_ev;
    let v_abandon = -input.abandon_cost + input.handoff_value;
    let mut choice = Choice::Continue;
    let mut best = v_continue;
    if v_pivot > best {
        best = v_pivot;
        choice = Choice::Pivot;
    }
    if let Some(h) = v_help {
        if h > best {
            best = h;
            choice = Choice::Help;
        }
    }
    if v_abandon > best {
        choice = Choice::Abandon;
    }
    // Info: (20261219 - Luphia) 必須放棄的條件：有明顯可行的下一步時不放棄
    if input.must_abandon && !input.has_viable_next_step {
        choice = Choice::Abandon;
    }
    if choice == Choice::Abandon && input.owner_task {
        choice = Choice::AskOwnerToAbandon;
    }
    Decision {
        choice,
        v_continue,
        v_pivot,
        v_help,
        v_abandon,
    }
}

/// Info: (20261219 - Luphia) 放棄或轉向時的交接包（PLAN §6.1）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Handoff {
    pub request: String,
    pub completed: Vec<String>,
    /// Info: (20261219 - Luphia) （方法, 失敗原因, 事件編號）
    pub attempts: Vec<(String, String, Vec<u64>)>,
    pub next_steps: Vec<String>,
    pub remaining_budget: u64,
}

impl Handoff {
    /// Info: (20261219 - Luphia) 轉向時取代舊軌跡的摘要：只放事實與結論，不放推理過程。
    pub fn to_summary(&self) -> String {
        let mut s = format!("原始請求：{}\n", self.request);
        if !self.completed.is_empty() {
            s.push_str("已完成：\n");
            for c in &self.completed {
                s.push_str(&format!("- {c}\n"));
            }
        }
        if !self.attempts.is_empty() {
            s.push_str("走不通的路：\n");
            for (m, why, evs) in &self.attempts {
                let evs: Vec<String> = evs.iter().map(|e| format!("#{e}")).collect();
                s.push_str(&format!("- {m}：{why}（事件 {}）\n", evs.join("、")));
            }
        }
        if !self.next_steps.is_empty() {
            s.push_str("還沒試過的方向：\n");
            for n in &self.next_steps {
                s.push_str(&format!("- {n}\n"));
            }
        }
        s.push_str(&format!(
            "剩餘預算：{}（micro-nanite）\n",
            self.remaining_budget
        ));
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_types::sha256;

    fn obs(action: &[u8], done: bool, spent: f64) -> StepObservation {
        StepObservation {
            action: Some(sha256(action)),
            error: None,
            completed_subgoal: done,
            spent_frac: spent,
            elapsed_s: 1,
        }
    }

    #[test]
    fn stall_triggers_after_threshold_and_resets_on_progress() {
        let mut m = Monitor::new(
            MonitorConfig {
                stall_steps: 3,
                ..Default::default()
            },
            4,
        );
        assert!(m.observe(&obs(b"a", false, 0.0)).is_empty());
        assert!(m.observe(&obs(b"b", false, 0.0)).is_empty());
        let s = m.observe(&obs(b"c", false, 0.0));
        assert_eq!(
            s,
            vec![Signal::Stalled {
                steps_since_progress: 3
            }]
        );
        assert!(m.observe(&obs(b"d", true, 0.1)).is_empty());
        assert_eq!(m.progress(), 0.25);
    }

    #[test]
    fn volatile_tasks_have_lower_threshold() {
        let mut m = Monitor::new(
            MonitorConfig {
                stall_steps: 8,
                volatile: true,
                ..Default::default()
            },
            4,
        );
        let mut fired = 0;
        for i in 0..4u8 {
            if !m.observe(&obs(&[i], false, 0.0)).is_empty() {
                fired = i + 1;
                break;
            }
        }
        assert_eq!(fired, 4);
    }

    #[test]
    fn repetition_and_burn_rate() {
        let mut m = Monitor::new(MonitorConfig::default(), 10);
        m.observe(&obs(b"same", false, 0.1));
        m.observe(&obs(b"same", false, 0.2));
        let s = m.observe(&obs(b"same", false, 0.35));
        assert!(s.contains(&Signal::RepeatedAction { count: 3 }));
        assert!(s.contains(&Signal::BurningTooFast {
            spent_pct: 35,
            progress_pct: 0
        }));
        let mut m = Monitor::new(MonitorConfig::default(), 10);
        let err = sha256(b"E0425");
        for i in 0..3u8 {
            let s = m.observe(&StepObservation {
                action: Some(sha256(&[i])),
                error: Some(err),
                ..Default::default()
            });
            if i == 2 {
                assert!(s.contains(&Signal::RepeatedError { count: 3 }));
            }
        }
    }

    #[test]
    fn timeout_signal_and_assessment_trigger() {
        let mut m = Monitor::new(
            MonitorConfig {
                step_timeout_s: 10,
                ..Default::default()
            },
            2,
        );
        let o = StepObservation {
            elapsed_s: 11,
            ..Default::default()
        };
        let s = m.observe(&o);
        assert_eq!(s, vec![Signal::Timeout { elapsed_s: 11 }]);
        assert!(Monitor::wants_assessment(&s, &o));
        let o2 = StepObservation {
            completed_subgoal: true,
            ..Default::default()
        };
        let s2 = m.observe(&o2);
        assert!(Monitor::wants_assessment(&s2, &o2));
        assert!(!Monitor::wants_assessment(&[], &StepObservation::default()));
    }

    #[test]
    fn calibration_discounts_sparse_and_learns_overconfidence() {
        let mut c = Calibration::default();
        assert!((c.adjust(0.9) - 0.72).abs() < 1e-9);
        // Info: (20261219 - Luphia) 這個 drone 說 0.9 的時候只有一半成功
        for i in 0..30 {
            c.record(0.9, i % 2 == 0);
        }
        assert!((c.adjust(0.9) - 0.5).abs() < 1e-9);
        // Info: (20261219 - Luphia) 0.3 附近沒有紀錄：用全體比值 0.5/0.9 修正
        assert!((c.adjust(0.3) - 0.3 * 0.5 / 0.9).abs() < 1e-9);
    }

    fn base() -> DecisionInput {
        DecisionInput {
            value: 100.0,
            p_continue: 0.8,
            remaining_cost: 10.0,
            p_pivot: 0.5,
            pivot_cost: 20.0,
            help_ev: None,
            abandon_cost: 20.0,
            handoff_value: 5.0,
            must_abandon: false,
            has_viable_next_step: true,
            owner_task: false,
        }
    }

    #[test]
    fn continue_when_promising() {
        let d = decide(&base(), &Calibration::default());
        assert_eq!(d.choice, Choice::Continue);
        assert!((d.v_continue - (0.8 * 0.8 * 100.0 - 10.0)).abs() < 1e-9);
    }

    #[test]
    fn pivot_or_abandon_when_hopeless() {
        let mut i = base();
        i.p_continue = 0.05;
        i.remaining_cost = 30.0;
        assert_eq!(decide(&i, &Calibration::default()).choice, Choice::Pivot);
        i.p_pivot = 0.05;
        assert_eq!(decide(&i, &Calibration::default()).choice, Choice::Abandon);
        i.help_ev = Some(10.0);
        assert_eq!(decide(&i, &Calibration::default()).choice, Choice::Help);
    }

    #[test]
    fn mandatory_abandon_respects_viable_next_step_and_owner() {
        let mut i = base();
        i.must_abandon = true;
        assert_eq!(decide(&i, &Calibration::default()).choice, Choice::Continue);
        i.has_viable_next_step = false;
        assert_eq!(decide(&i, &Calibration::default()).choice, Choice::Abandon);
        i.owner_task = true;
        assert_eq!(
            decide(&i, &Calibration::default()).choice,
            Choice::AskOwnerToAbandon
        );
    }

    #[test]
    fn handoff_summary_has_no_reasoning() {
        let h = Handoff {
            request: "修好登入".into(),
            completed: vec!["重現錯誤".into()],
            attempts: vec![(
                "換 token 格式".into(),
                "伺服器仍回 401".into(),
                vec![12, 15],
            )],
            next_steps: vec!["檢查時鐘偏移".into()],
            remaining_budget: 3_000_000,
        };
        let s = h.to_summary();
        assert!(s.contains("走不通的路"));
        assert!(s.contains("#12、#15"));
        assert!(s.contains("檢查時鐘偏移"));
    }
}
