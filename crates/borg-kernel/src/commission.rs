//! Info: (20261219 - Luphia)
//! 委託在 Kernel 的部分（PLAN §7.4、§7.6；CHAIN.md §4.1；規則在 `borg_mind::commission`；M6 第 3 段）。
//! droned 負責鏈與 Vinculum（`borg-bin::commission`），兩邊以 `state/commission/` 的檔案交接。
//!
//! **承接方**
//! - `offers/<編號>.toml`：公開（或指定給自己）的委託。心跳時評估：主人開啟承接、指令沒有禁止
//!   `commission.accept`、說明格式正確、互動姿態不是紅、負債時只接免保證金的；再問模型可行性（成功機率、
//!   步數），算 EV 與 ¼ Kelly，行動代謝加保證金不超過曝險上限。要承接就寫 `accept/<編號>`（指定給自己而不
//!   接時寫 `decline/<編號>`）。
//! - `accepted/<編號>.toml`：已上鏈承接。開工作任務（`peer:<委託方>`，和其他 Borg 交辦的任務一樣有對象摘要）。
//! - 工作任務成功結束：在工作目錄跑說明的驗收指令，全部通過才把交付的檔案放進 `deliver/<編號>/`；
//!   不通過就不交付（期限過後保證金歸委託方）。
//! - `rejected/<編號>.toml`：被退件。拿自己交付的檔案再跑一次驗收；通過就寫 `dispute/<編號>` 申請仲裁，
//!   不通過就接受退件。
//!
//! **委託方**
//! - 主人或雇主交辦的任務裡，模型以 `tool commission post <說明.md> <報酬> [小時] [承接者]` 發布；報酬算進
//!   這個任務的預算（沒有預算上限時一次最多 `commission_post_max`）。寫 `post/<任務>-<序號>.toml`。
//! - `received/<編號>.toml`（droned 已解密的交付在 `received/<編號>/`）：在沙箱跑驗收指令，全部通過寫
//!   `approve/<編號>`，否則 `reject/<編號>`；交付的檔案複製到發布任務的工作目錄 `commissions/<編號>/`。
//!
//! **結案**：`closed/<編號>.toml` → `Commission` 事件與 `Interaction`（對方這次的表現）。

use crate::task::TaskState;
use crate::{lexical, Kernel, KernelError};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::commission::{self as cm, Note, Offer, PostRequest, Spec};
use borg_mind::peers::{self as pm, Situation};
use borg_types::{Action, ActionClass, MicroNanite, NANITE};
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 交付期限換算：一小時的區塊數（6 秒一塊）。
pub const BLOCKS_PER_HOUR: u64 = 600;

fn toml_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    v.sort();
    v
}

fn move_into(path: &Path, sub: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new(".")).join(sub);
    std::fs::create_dir_all(&dir)?;
    std::fs::rename(path, dir.join(path.file_name().unwrap_or_default()))
}

fn nanite(m: u64) -> String {
    format!("{:.2}", m as f64 / NANITE as f64)
}

/// Info: (20261219 - Luphia) 複製目錄（只有一般檔案與子目錄）。
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        let t = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &t)?;
        } else if p.is_file() {
            std::fs::copy(&p, &t)?;
        }
    }
    Ok(())
}

impl Kernel {
    fn cm_dir(&self, sub: &str) -> PathBuf {
        self.cfg.state_dir.join("commission").join(sub)
    }

    fn cm_log(
        &mut self,
        now: u64,
        task: Option<&str>,
        id: u64,
        action: &str,
        detail: String,
    ) -> Result<(), KernelError> {
        self.log.append(
            now,
            task,
            EventBody::Commission {
                id,
                action: action.into(),
                detail,
            },
        )?;
        Ok(())
    }

    fn cm_allowed(&self, name: &str, class: ActionClass) -> bool {
        let a = Action::new(class, name);
        self.engine.as_ref().is_some_and(|e| {
            !matches!(
                e.evaluate(&a, Default::default()),
                borg_directive::Verdict::Forbid { .. }
            )
        })
    }

    /// Info: (20261219 - Luphia) 心跳時處理 droned 交來的委託檔案。
    pub(crate) fn commission_heartbeat(&mut self, now: u64) -> Result<(), KernelError> {
        for f in toml_files(&self.cm_dir("offers")) {
            if let Ok(o) = Offer::parse(&std::fs::read_to_string(&f)?) {
                self.evaluate_offer(now, &o)?;
            }
            move_into(&f, "seen")?;
        }
        for f in toml_files(&self.cm_dir("accepted")) {
            if let Ok(o) = Offer::parse(&std::fs::read_to_string(&f)?) {
                self.start_commission_work(now, &o)?;
            }
            move_into(&f, "started")?;
        }
        self.finish_commission_work(now)?;
        for f in toml_files(&self.cm_dir("rejected")) {
            if let Ok(n) = Note::parse(&std::fs::read_to_string(&f)?) {
                self.consider_dispute(now, &n)?;
            }
            move_into(&f, "seen")?;
        }
        for f in toml_files(&self.cm_dir("posted")) {
            if let Ok(n) = Note::parse(&std::fs::read_to_string(&f)?) {
                let task = (!n.task.is_empty()).then_some(n.task.clone());
                self.cm_log(
                    now,
                    task.as_deref(),
                    n.id,
                    "posted",
                    format!("報酬 {}", nanite(n.reward)),
                )?;
            }
            move_into(&f, "seen")?;
        }
        for f in toml_files(&self.cm_dir("received")) {
            if let Ok(n) = Note::parse(&std::fs::read_to_string(&f)?) {
                self.review_delivery(now, &n)?;
            }
            move_into(&f, "seen")?;
        }
        for f in toml_files(&self.cm_dir("closed")) {
            if let Ok(n) = Note::parse(&std::fs::read_to_string(&f)?) {
                self.commission_closed(now, &n)?;
            }
            std::fs::remove_file(&f)?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 承接或不承接；回傳理由（也記成事件）。
    fn evaluate_offer(&mut self, now: u64, o: &Offer) -> Result<(), KernelError> {
        let decision = self.offer_decision(now, o)?;
        let (action, file) = match &decision {
            Ok(_) => ("accepting", "accept"),
            Err(_) => ("declined", "decline"),
        };
        let reason = decision.unwrap_or_else(|e| e);
        if action == "accepting" || o.assigned {
            let dir = self.cm_dir(file);
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(o.id.to_string()), format!("{reason}\n"))?;
        }
        self.cm_log(now, None, o.id, action, reason)
    }

    fn offer_decision(
        &mut self,
        now: u64,
        o: &Offer,
    ) -> Result<Result<String, String>, KernelError> {
        if !self.cfg.commissions {
            return Ok(Err("沒有開啟自動承接".into()));
        }
        if let Some(h) = self.active_hire() {
            return Ok(Err(format!("雇用 #{} 期間不接其他委託", h.id)));
        }
        if !self.cm_allowed("commission.accept", ActionClass::PublicCommit) {
            return Ok(Err("指令禁止承接委託（commission.accept）".into()));
        }
        let spec = match Spec::parse(&o.spec) {
            Ok(s) => s,
            Err(e) => return Ok(Err(format!("說明不合格式：{e}"))),
        };
        if o.in_debt && o.deposit > 0 {
            return Ok(Err("負債中只能承接不必押保證金的委託".into()));
        }
        let peer = o.client.to_lowercase();
        let (st, limit) = self.peer_limit(
            now,
            &peer,
            &Situation {
                public_red: o.public_red,
                outstanding: o.deposit,
                low_balance: o.client_low,
                ..Default::default()
            },
        );
        if st == pm::Stance::Red {
            return Ok(Err(format!("委託方 {peer} 的互動姿態是紅")));
        }
        let tools = borg_tools::Tools::new(&self.cfg.genome_dir)
            .context_list(20, 80)
            .unwrap_or_default();
        let prompt = cm::feasibility_prompt(&spec, o.reward, o.deposit, &tools);
        let label = format!("commission-{}", o.id);
        let Some((text, _)) = self.ask_model(now, &label, "feasibility", None, &[], prompt)? else {
            return Ok(Err("沒有可用的模型做可行性判斷".into()));
        };
        let Some(mut f) = cm::parse_feasibility(&text) else {
            return Ok(Err("可行性判斷的回覆看不懂".into()));
        };
        // Info: (20261219 - Luphia) 以自己過去承接的結果校準模型估的機率（紀錄少於 20 件時打八折；2026-12-07 評估：修正問法後模型對做得到
        // Info: (20261219 - Luphia) 的工作一律估 0.85–0.9，長任務實際只有 57%）
        let raw = f.p;
        let cal = self.commission_calibration();
        f.p = cal.adjust(raw);
        let d = cm::decide(
            &f,
            o.reward,
            o.deposit,
            self.cfg.commission_step_cost,
            o.free,
            self.cfg.risk_appetite,
        );
        let calibrated = format!("模型估 {raw:.2}，依過去 {} 件校準為 {:.2}", cal.len(), f.p);
        if !d.accept {
            return Ok(Err(format!("{}；{calibrated}", d.reason)));
        }
        let exposure = o.deposit + self.cfg.commission_step_cost * f.steps.max(1) as u64;
        if exposure > limit {
            return Ok(Err(format!(
                "保證金加行動代謝 {} nanite 超過對 {peer} 的曝險上限 {} nanite（{}）",
                nanite(exposure),
                nanite(limit),
                st.label()
            )));
        }
        // Info: (20261219 - Luphia) 承接的話記下模型估的機率，結案時和結果一起放進校準紀錄
        let dir = self.cm_dir("feasibility");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(o.id.to_string()), format!("{raw}\n"))?;
        Ok(Ok(format!("{}；{calibrated}", d.reason)))
    }

    /// Info: (20261219 - Luphia) 承接委託的校準紀錄（模型估的機率, 有沒有拿到報酬），`state/commission/calibration.json`。
    pub fn commission_calibration(&self) -> borg_mind::Calibration {
        std::fs::read(self.cm_dir("calibration.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Info: (20261219 - Luphia) 結案時把承接前估的機率和結果記進校準紀錄：完成或陪審判給自己一半以上算成功。
    fn record_feasibility(&mut self, n: &Note) -> Result<(), KernelError> {
        let f = self.cm_dir("feasibility").join(n.id.to_string());
        let Some(p) = std::fs::read_to_string(&f)
            .ok()
            .and_then(|t| t.trim().parse::<f64>().ok())
        else {
            return Ok(());
        };
        let ok = n.outcome == "completed" || (n.outcome == "resolved" && n.award_pct >= 50);
        let mut cal = self.commission_calibration();
        cal.record(p, ok);
        std::fs::write(
            self.cm_dir("calibration.json"),
            serde_json::to_vec(&cal).unwrap_or_default(),
        )?;
        std::fs::remove_file(f)?;
        Ok(())
    }

    fn start_commission_work(&mut self, now: u64, o: &Offer) -> Result<(), KernelError> {
        let Ok(spec) = Spec::parse(&o.spec) else {
            return Ok(());
        };
        let from = format!("{}{}", cm::WORK_FROM, o.client.to_lowercase());
        let req = cm::work_request(o.id, &spec, o.reward, o.deadline);
        let id = self.create_task(now, &req, &from, None, None)?;
        std::fs::write(self.workdir(&id).join(".commission.md"), &o.spec)?;
        self.cm_log(now, Some(&id), o.id, "working", id.clone())
    }

    /// Info: (20261219 - Luphia) 進行中的委託工作：(委託編號, 任務)，還沒交付或判定失敗的。
    fn commission_work(&self) -> Vec<(u64, String)> {
        let mut work: Vec<(u64, String)> = Vec::new();
        for e in self.log.events() {
            if let EventBody::Commission { id, action, detail } = &e.body {
                match action.as_str() {
                    "working" => work.push((*id, detail.clone())),
                    "delivering" | "failed" => work.retain(|(i, _)| i != id),
                    _ => {}
                }
            }
        }
        work
    }

    /// Info: (20261219 - Luphia) 在 `dir` 跑說明的驗收指令：(全部通過, 說明)。
    fn run_checks(
        &mut self,
        now: u64,
        label: &str,
        spec: &Spec,
        dir: &Path,
    ) -> Result<(bool, String), KernelError> {
        let genome = self.cfg.genome_dir.clone();
        let mut lines = Vec::new();
        let mut all = true;
        for (i, c) in spec.header.checks.iter().enumerate() {
            let r = self.rerun_output(now, &format!("{label}.check{i}"), c, dir, &genome)?;
            let ok = r.as_ref().is_some_and(|(ok, _)| *ok);
            all &= ok;
            lines.push(format!(
                "`{c}`：{}",
                match r {
                    Some((true, _)) => "通過".to_owned(),
                    Some((false, out)) => format!(
                        "沒有通過（{}）",
                        out.trim().chars().take(200).collect::<String>()
                    ),
                    None => "無法執行".to_owned(),
                }
            ));
        }
        Ok((all, lines.join("；")))
    }

    fn finish_commission_work(&mut self, now: u64) -> Result<(), KernelError> {
        for (id, task) in self.commission_work() {
            let Ok(st) = self.task(&task) else { continue };
            let Some(outcome) = st.outcome else { continue };
            let wd = self.workdir(&task);
            let spec = std::fs::read_to_string(wd.join(".commission.md"))
                .ok()
                .and_then(|t| Spec::parse(&t).ok());
            let Some(spec) = spec else {
                self.cm_log(now, Some(&task), id, "failed", "找不到委託說明".into())?;
                continue;
            };
            if outcome != TaskOutcome::Success {
                self.cm_log(
                    now,
                    Some(&task),
                    id,
                    "failed",
                    format!("工作任務沒有完成（{outcome:?}）"),
                )?;
                continue;
            }
            let (ok, detail) = self.run_checks(now, &format!("commission-{id}"), &spec, &wd)?;
            if !ok {
                self.cm_log(
                    now,
                    Some(&task),
                    id,
                    "failed",
                    format!("交付前的驗收沒有通過：{detail}"),
                )?;
                continue;
            }
            let out = self.cm_dir("deliver").join(id.to_string());
            for f in &spec.header.deliver {
                let src = lexical(&wd.join(f));
                if !src.starts_with(lexical(&wd)) || !src.is_file() {
                    self.cm_log(
                        now,
                        Some(&task),
                        id,
                        "failed",
                        format!("交付的檔案 {f} 不存在"),
                    )?;
                    let _ = std::fs::remove_dir_all(&out);
                    return Ok(());
                }
                let dst = out.join(f);
                std::fs::create_dir_all(dst.parent().unwrap_or(&out))?;
                std::fs::copy(&src, &dst)?;
            }
            std::fs::write(
                self.cm_dir("deliver").join(format!("{id}.toml")),
                Note {
                    id,
                    ..Default::default()
                }
                .to_toml(),
            )?;
            self.cm_log(now, Some(&task), id, "delivering", detail)?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 被退件：拿自己交付的檔案再驗收一次，通過就申請仲裁。
    fn consider_dispute(&mut self, now: u64, n: &Note) -> Result<(), KernelError> {
        let files = self.cm_dir("deliver/sent").join(n.id.to_string());
        let spec = Spec::parse(&n.spec);
        let (ok, detail) = match (&spec, files.is_dir()) {
            (Ok(s), true) => {
                let scratch = self.cm_dir("recheck").join(n.id.to_string());
                let _ = std::fs::remove_dir_all(&scratch);
                copy_dir(&files, &scratch)?;
                let r =
                    self.run_checks(now, &format!("commission-{}-recheck", n.id), s, &scratch)?;
                let _ = std::fs::remove_dir_all(&scratch);
                r
            }
            _ => (false, "找不到自己交付的檔案或說明".into()),
        };
        if ok && self.cm_allowed("commission.dispute", ActionClass::PublicCommit) {
            let dir = self.cm_dir("dispute");
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(n.id.to_string()), format!("{detail}\n"))?;
            self.cm_log(
                now,
                None,
                n.id,
                "disputing",
                format!("自己重跑驗收：{detail}"),
            )
        } else {
            self.cm_log(now, None, n.id, "conceded", detail)
        }
    }

    /// Info: (20261219 - Luphia) `tool commission post <說明.md> <報酬 nanite> [小時] [承接者]`。
    pub(crate) fn commission_post(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        workdir: &Path,
        args: &str,
    ) -> Result<Result<String, String>, KernelError> {
        if state.from != "owner" && !borg_mind::hire::is_employer(&state.from) {
            return Ok(Err("只有主人或雇主交辦的任務可以發布委託".into()));
        }
        let a: Vec<&str> = args.split_whitespace().collect();
        let (Some(file), Some(reward)) = (a.first(), a.get(1)) else {
            return Ok(Err(
                "用法：tool commission post <說明.md> <報酬 nanite> [小時] [承接者地址]".into(),
            ));
        };
        let Some(reward) = reward
            .parse::<f64>()
            .ok()
            .filter(|r| r.is_finite() && *r >= 0.5)
        else {
            return Ok(Err("報酬至少 0.5 nanite".into()));
        };
        let reward = (reward * NANITE as f64).round() as MicroNanite;
        let hours = match a.get(2) {
            Some(h) => match h.parse::<u64>() {
                Ok(h) if (1..=720).contains(&h) => h,
                _ => return Ok(Err("期限是 1 到 720 小時".into())),
            },
            None => 24,
        };
        let assignee = a.get(3).map(|s| s.to_lowercase()).unwrap_or_default();
        if !assignee.is_empty() && !(assignee.starts_with("0x") && assignee.len() == 42) {
            return Ok(Err(format!("{assignee} 不是地址")));
        }
        let path = lexical(&workdir.join(file));
        if !path.starts_with(lexical(workdir)) {
            return Ok(Err("說明檔必須在任務工作目錄內".into()));
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => return Ok(Err(format!("{file}：{e}"))),
        };
        let spec = match Spec::parse(&text) {
            Ok(s) => s,
            Err(e) => return Ok(Err(e)),
        };
        // Info: (20261219 - Luphia) 隱私：說明是公開的
        let found = self.privacy_scan(state, &text);
        if !found.is_empty() {
            return Ok(Err(format!(
                "說明會公開，隱私掃描沒有通過：含有{}",
                borg_mind::privacy::explain(&found)
            )));
        }
        if !self.cm_allowed("commission.post", ActionClass::Transfer) {
            return Ok(Err("指令禁止發布委託（commission.post）".into()));
        }
        // Info: (20261219 - Luphia) 預算：這個任務已發布的報酬加這一次
        let posted: Vec<u64> = self
            .log
            .events()
            .iter()
            .filter(|e| e.task.as_deref() == Some(id))
            .filter_map(|e| match &e.body {
                EventBody::Commission { action, detail, .. } if action == "posting" => detail
                    .split_whitespace()
                    .nth(1)
                    .and_then(|r| r.parse().ok()),
                _ => None,
            })
            .collect();
        let used: u64 = posted.iter().sum::<u64>() + state.spent;
        let cap = if state.budget > 0 {
            state.budget
        } else {
            self.cfg.commission_post_max
        };
        if used + reward > cap {
            return Ok(Err(format!(
                "報酬 {} nanite 超過這個任務剩下的預算 {} nanite",
                nanite(reward),
                nanite(cap.saturating_sub(used))
            )));
        }
        if !assignee.is_empty() {
            let (st, _) = self.peer_limit(now, &assignee, &Situation::default());
            if st == pm::Stance::Red {
                return Ok(Err(format!("{assignee} 的互動姿態是紅：不發布給對方")));
            }
        }
        let n = posted.len() as u32 + 1;
        let req = PostRequest {
            task: id.to_owned(),
            n,
            spec: spec.to_markdown(),
            reward,
            deliver_blocks: hours * BLOCKS_PER_HOUR,
            assignee: assignee.clone(),
        };
        let dir = self.cm_dir("post");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("{id}-{n}.toml")), req.to_toml())?;
        self.cm_log(now, Some(id), 0, "posting", format!("{id}-{n} {reward}"))?;
        Ok(Ok(format!(
            "委託「{}」已交給 droned 發布（報酬 {} nanite 鎖進協定，期限 {hours} 小時{}）。交付後 Kernel 依 checks 驗收，\
通過才付款；交付的檔案會放進工作目錄的 commissions/<編號>/。不必等它完成。",
            spec.header.title,
            nanite(reward),
            if assignee.is_empty() { String::new() } else { format!("，指定 {assignee}") }
        )))
    }

    /// Info: (20261219 - Luphia) 委託方收到交付：驗收並決定付款或退件。
    fn review_delivery(&mut self, now: u64, n: &Note) -> Result<(), KernelError> {
        let files = self.cm_dir("received").join(n.id.to_string());
        let spec = Spec::parse(&n.spec);
        let (ok, detail) = match (&spec, files.is_dir()) {
            (Ok(s), true) => {
                let scratch = self.cm_dir("review").join(n.id.to_string());
                let _ = std::fs::remove_dir_all(&scratch);
                copy_dir(&files, &scratch)?;
                let r =
                    self.run_checks(now, &format!("commission-{}-review", n.id), s, &scratch)?;
                let _ = std::fs::remove_dir_all(&scratch);
                r
            }
            (Err(e), _) => (false, format!("說明看不懂：{e}")),
            _ => (false, "沒有收到交付的檔案".into()),
        };
        let task = (!n.task.is_empty()).then_some(n.task.clone());
        if let Some(t) = &task {
            if files.is_dir() {
                copy_dir(
                    &files,
                    &self.workdir(t).join("commissions").join(n.id.to_string()),
                )?;
            }
        }
        self.cm_log(now, task.as_deref(), n.id, "received", detail.clone())?;
        let (file, action) = if ok {
            ("approve", "approving")
        } else {
            ("reject", "rejecting")
        };
        let dir = self.cm_dir(file);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(n.id.to_string()), format!("{detail}\n"))?;
        self.cm_log(now, task.as_deref(), n.id, action, detail)
    }

    /// Info: (20261219 - Luphia) 結案：記下對方這次的表現。
    fn commission_closed(&mut self, now: u64, n: &Note) -> Result<(), KernelError> {
        let peer = n.peer.to_lowercase();
        let provider = n.role == "provider";
        if provider {
            self.record_feasibility(n)?;
        }
        let outcome = match (provider, n.outcome.as_str()) {
            // Info: (20261219 - Luphia) 承接方看委託方：付款就是成功；退件而陪審判給自己一半以上，是對方不對
            (true, "completed") => Some(pm::SUCCESS),
            (true, "resolved") if n.award_pct >= 50 => Some(pm::FAILURE),
            // Info: (20261219 - Luphia) 委託方看承接方：完成是成功；沒有交付、或退件後沒有爭議、或陪審判給承接方不到一半，是對方不對
            (false, "completed") => Some(pm::SUCCESS),
            (false, "reopened") | (false, "refunded") => Some(pm::FAILURE),
            (false, "resolved") if n.award_pct < 50 => Some(pm::FAILURE),
            _ => None,
        };
        if let (Some(o), false) = (outcome, peer.is_empty()) {
            let paid = if provider && o == pm::SUCCESS {
                n.reward
            } else {
                0
            };
            self.record_interaction(now, None, &peer, o, n.reward, paid)?;
        }
        let task = (!n.task.is_empty()).then_some(n.task.clone());
        self.cm_log(
            now,
            task.as_deref(),
            n.id,
            "closed",
            format!(
                "{}（{}）{}",
                n.outcome,
                n.role,
                if n.outcome == "resolved" {
                    format!("，判給承接方 {}%", n.award_pct)
                } else {
                    String::new()
                }
            ),
        )
    }
}
