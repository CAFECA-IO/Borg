//! Info: (20261219 - Luphia)
//! 前沿檢查、`ask_remote` 與 `tool contribute`（PLAN §5.2、§9.6.2；`docs/decisions/2026-11-18-m5-scope.md`）。
//!
//! - **Collective 模型**：`KernelConfig::collective_model`（空字串時不看模型）；服務它的公開 Locutus 才是
//!   前沿檢查與 `ask_remote` 的對象。
//! - **前沿檢查**：依單元雜湊排序挑 2 個 Collective Locutus（不足 2 個時有幾個用幾個並記下數量；鏈上的信標
//!   指定在 M5 第 2 步），各問 3 次（標準問法與兩種改寫）。信心低於 0.5 算答不出；其餘由單元的檢查指令
//!   判定（在暫存目錄經行動管線執行，不裁決），沒有檢查指令時由另一個 Locutus 比對已驗證的答案。
//! - **`tool contribute <檔案>`**：解析單元 → 類型、語言、授權、分級 → 訓練價值的排除規則 → 模板（本機同一天
//!   同一個模板只收 1 個）→ 隱私掃描 → 主人指令的 `data.contribute` → 以檢查指令重跑已驗證的答案 → 前沿
//!   檢查 → 寫進 `state/outbox/<單元>.md`、記 `Contribution` 事件。兩段式提交在鏈的步驟接上。
//! - 呼叫的模型請求記在 `<任務>.frontier` 底下，照常計費。

use crate::providers::to_prompt;
use crate::task::{TaskState, JUDGE_MODEL_PREFIX};
use crate::{Kernel, KernelError};
use borg_events::model::{record_reply, record_request, InputSection, ModelInput};
use borg_events::EventBody;
use borg_llm::pool::{LlmRequest, Purpose};
use borg_llm::RouteInput;
use borg_mind::unit::{self as um, Attempt, Unit};
use borg_types::{sha256, Action, ActionClass};
use std::path::Path;

/// Info: (20261219 - Luphia) 前沿檢查最多問幾個 Collective Locutus。
pub const FRONTIER_LOCUTUS: usize = 2;
/// Info: (20261219 - Luphia) 可以接受的授權（允許訓練與再散布）。
const LICENSES: [&str; 8] = [
    "CC0-1.0",
    "CC-BY-4.0",
    "CC-BY-SA-4.0",
    "MIT",
    "Apache-2.0",
    "public-domain",
    "own",
    "OGDL-Taiwan-1.0",
];

impl Kernel {
    /// Info: (20261219 - Luphia) 服務 Collective 模型的 Locutus，依 `seed` 排序（前沿檢查的指定順序）。
    pub fn collective_locutus(&self, seed: &str) -> Vec<String> {
        let mut v = self.pool.serving(&self.cfg.collective_model);
        v.sort_by_key(|id| sha256(format!("{seed}\u{0}{id}").as_bytes()).to_hex());
        v
    }

    /// Info: (20261219 - Luphia) 問一個模型一次並記錄（`on`：指定的 Locutus；None 時以裁決的方式另找一個、排除 `exclude`）。
    pub(crate) fn ask_model(
        &mut self,
        now: u64,
        label: &str,
        kind: &str,
        on: Option<&str>,
        exclude: &[String],
        prompt: String,
    ) -> Result<Option<(String, String)>, KernelError> {
        let input = ModelInput {
            model: format!("{JUDGE_MODEL_PREFIX}{kind}:{}", self.cfg.model),
            sections: vec![InputSection {
                name: kind.into(),
                private: false,
                text: prompt,
            }],
        };
        let h = record_request(&mut self.log, &mut self.blobs, now, label, &input, None)?;
        let req = LlmRequest {
            model: if self.cfg.collective_model.is_empty() {
                self.cfg.model.clone()
            } else {
                self.cfg.collective_model.clone()
            },
            prompt: to_prompt(&input),
            max_tokens: self.cfg.max_tokens,
            schema: None,
            idem_key: h,
            images: vec![],
        };
        let r = match on {
            Some(id) => self.pool.complete_on(id, &req, now),
            None => {
                let route = RouteInput {
                    has_private_data: false,
                    private_locutus_available: false,
                    owner_forbids_public: self.cfg.owner_forbids_public,
                    public_reachable: true,
                };
                self.pool
                    .complete(&req, route, Purpose::Judge, exclude, now)
            }
        };
        let Ok(c) = r else { return Ok(None) };
        record_reply(
            &mut self.log,
            &mut self.blobs,
            now,
            label,
            h,
            &c.text,
            Some(&c.locutus),
        )?;
        self.log.append(
            now,
            Some(label),
            EventBody::Infer {
                locutus: c.locutus.clone(),
                tokens_in: c.billed.tokens_in,
                tokens_cached: c.billed.tokens_cached,
                tokens_out: c.billed.tokens_out,
                cost: c.cost,
            },
        )?;
        Ok(Some((c.text, c.locutus)))
    }

    /// Info: (20261219 - Luphia) 判定一個回答：檢查指令優先，否則審查模型。回傳 (判定, 理由)。
    fn grade(
        &mut self,
        now: u64,
        label: &str,
        u: &Unit,
        answer: &str,
        answered_by: &str,
        dir: &Path,
    ) -> Result<(String, String), KernelError> {
        if let Some(check) = &u.check {
            let ok = self.run_unit_check(now, label, check, answer, dir)?;
            return Ok(match ok {
                Some(true) => (um::CORRECT.into(), "檢查指令通過".into()),
                Some(false) => (um::WRONG.into(), "檢查指令沒有通過".into()),
                None => ("ungraded".into(), "檢查指令無法執行".into()),
            });
        }
        let prompt = um::grade_prompt(&u.question, &u.answer, answer);
        let graded = self
            .ask_model(now, label, "grade", None, &[answered_by.to_owned()], prompt)?
            .and_then(|(t, by)| um::parse_grade(&t).map(|(v, w)| (v, format!("{by}：{w}"))));
        Ok(graded.unwrap_or_else(|| ("ungraded".into(), "沒有可以比對的審查模型".into())))
    }

    /// Info: (20261219 - Luphia) 在 `dir` 寫入回答、執行單元的檢查指令（`{answer_file}` 換成 `answer.txt`）。
    pub(crate) fn run_unit_check(
        &mut self,
        now: u64,
        label: &str,
        check: &str,
        answer: &str,
        dir: &Path,
    ) -> Result<Option<bool>, KernelError> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join("answer.txt"), answer)?;
        let cmd = check.replace("{answer_file}", "answer.txt");
        let genome = self.cfg.genome_dir.clone();
        // Info: (20261219 - Luphia) 行動管線依（標籤, 步驟, 指令）去重：每個回答用自己的標籤，才不會拿到上一次的結果
        let label = format!(
            "{label}.check-{}",
            &sha256(answer.as_bytes()).to_hex()[..12]
        );
        let r = self.rerun(now, &label, 0, &[], Some(&cmd), dir, &genome);
        let _ = std::fs::remove_dir_all(dir);
        r
    }

    /// Info: (20261219 - Luphia)
    /// 前沿檢查：(每次詢問的紀錄, 實際問到的 Locutus 數)。
    ///
    /// `designated`：鏈上信標指定的營運者地址（`frontierLocutus`）；None 時在本機依單元雜湊挑選。
    pub fn frontier_check(
        &mut self,
        now: u64,
        label: &str,
        u: &Unit,
        designated: Option<&[String]>,
    ) -> Result<(Vec<Attempt>, u32), KernelError> {
        let seed = u.hash();
        let designated: Vec<String> = match designated {
            Some(ops) => ops
                .iter()
                .filter_map(|o| self.pool.by_operator(o))
                .collect(),
            None => self
                .collective_locutus(&seed)
                .into_iter()
                .take(FRONTIER_LOCUTUS)
                .collect(),
        };
        let [p1, p2] = um::paraphrases(&u.question);
        let phrasings = [
            ("original", u.question.clone()),
            ("paraphrase-1", p1),
            ("paraphrase-2", p2),
        ];
        let dir = self.cfg.state_dir.join("frontier").join(&seed[..16]);
        let mut out = Vec::new();
        let mut asked = 0;
        for loc in &designated {
            let mut any = false;
            for (name, q) in &phrasings {
                let Some((text, by)) =
                    self.ask_model(now, label, "frontier", Some(loc), &[], um::ask_prompt(q))?
                else {
                    continue;
                };
                any = true;
                let (answer, confidence) = um::parse_answer(&text);
                let (verdict, why) = if confidence < um::CONFIDENCE_MIN || answer.is_empty() {
                    (um::UNABLE.to_owned(), format!("信心 {confidence:.2}"))
                } else {
                    self.grade(now, label, u, &answer, &by, &dir)?
                };
                out.push(Attempt {
                    operator: self.pool.operator_of(&by),
                    locutus: by,
                    phrasing: (*name).into(),
                    answer,
                    confidence,
                    verdict,
                    why,
                });
            }
            if any {
                asked += 1;
            }
        }
        Ok((out, asked))
    }

    /// Info: (20261219 - Luphia) `ask_remote`：問 Collective 模型（發問前的隱私掃描在呼叫端）。
    pub(crate) fn ask_collective(
        &mut self,
        now: u64,
        id: &str,
        question: &str,
    ) -> Result<Option<(String, String)>, KernelError> {
        for loc in self.collective_locutus(id) {
            if let Some(r) = self.ask_model(
                now,
                id,
                "ask_remote",
                Some(&loc),
                &[],
                format!("回答下面的問題；不確定時照實說明。\n\n{question}"),
            )? {
                return Ok(Some(r));
            }
        }
        Ok(None)
    }

    /// Info: (20261219 - Luphia) `tool contribute <檔案>`：檢查貢獻條件、做前沿檢查，合格就放進 outbox。回傳給模型的說明。
    pub(crate) fn contribute(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        workdir: &Path,
        file: &str,
    ) -> Result<Result<String, String>, KernelError> {
        let path = crate::lexical(&workdir.join(file));
        if !path.starts_with(crate::lexical(workdir)) {
            return Ok(Err("單元檔必須在任務工作目錄內".into()));
        }
        let md = match std::fs::read_to_string(&path) {
            Ok(m) => m,
            Err(e) => return Ok(Err(format!("讀不到 {file}：{e}"))),
        };
        let mut u = match Unit::parse(&md) {
            Ok(u) => u,
            Err(e) => return Ok(Err(format!("單元格式錯誤：{e}"))),
        };
        let h = &u.header;
        if !um::TYPES.contains(&h.ty.as_str()) {
            return Ok(Err(format!("type 必須是 {} 之一", um::TYPES.join("、"))));
        }
        if h.lang != "zh-TW" && h.lang != "en" {
            return Ok(Err("lang 必須是 zh-TW 或 en".into()));
        }
        if h.domain.trim().is_empty() {
            return Ok(Err("缺少 domain".into()));
        }
        if !LICENSES.contains(&h.license.as_str()) {
            return Ok(Err(format!(
                "授權 {} 不在允許訓練與再散布的清單（{}）",
                h.license,
                LICENSES.join("、")
            )));
        }
        if h.verification.judge.trim().is_empty() || h.verification.result.trim().is_empty() {
            return Ok(Err(
                "缺少驗證（verification.judge、verification.result）：答案要先經過驗證".into(),
            ));
        }
        if h.kind == um::STARTER {
            return self.contribute_starter(now, id, state, u);
        }
        if u.check.is_none() && h.sources.is_empty() {
            return Ok(Err("沒有檢查指令的單元要附來源（sources）".into()));
        }
        // Info: (20261219 - Luphia) 訓練價值
        let disputed = h.sources.iter().any(|s| {
            s.starts_with("knowledge/")
                && std::fs::read_to_string(self.cfg.genome_dir.join(s))
                    .is_ok_and(|p| borg_mind::lessons::field(&p, "status") == Some("disputed"))
        });
        let ex = um::exclusions(&u, disputed);
        if !ex.is_empty() {
            return Ok(Err(format!(
                "沒有訓練價值：{}",
                ex.iter().map(|e| e.label()).collect::<Vec<_>>().join("、")
            )));
        }
        // Info: (20261219 - Luphia) 模板：本機同一天同一個模板只收 1 個（鏈上的限量另計）
        let template = um::template_key(&u.question);
        let day = now - now % 86_400;
        let used = self.log.events().iter().any(|e| {
            e.ts >= day
                && matches!(&e.body, EventBody::Contribution { template: t, .. } if *t == template)
        });
        if used {
            return Ok(Err(
                "今天已經提交過同一個題型模板的單元（每個身份每天 1 個）".into(),
            ));
        }
        // Info: (20261219 - Luphia) 隱私掃描
        let text = format!(
            "{}\n{}\n{}",
            u.question,
            u.answer,
            u.check.as_deref().unwrap_or("")
        );
        let found = self.privacy_scan(state, &text);
        if !found.is_empty() {
            return Ok(Err(format!(
                "隱私掃描沒有通過：含有{}",
                borg_mind::privacy::explain(&found)
            )));
        }
        // Info: (20261219 - Luphia) 指令：data.contribute。這裡只看禁止的條文；真正公開提交（兩段式提交）時照常經行動管線與裁決
        let action = Action::new(ActionClass::PublicCommit, "data.contribute")
            .with_attr("type", &u.header.ty)
            .with_attr("domain", &u.header.domain)
            .with_attr("lang", &u.header.lang);
        if let Some(e) = &self.engine {
            if let borg_directive::Verdict::Forbid { rule, .. } =
                e.evaluate(&action, Default::default())
            {
                return Ok(Err(format!("指令禁止這個貢獻（條文 {rule}）")));
            }
        }
        // Info: (20261219 - Luphia) 重跑驗證：以檢查指令驗證已驗證的答案（確定性）
        let label = format!("{id}.frontier");
        let dir = self.cfg.state_dir.join("frontier").join("verify");
        if let Some(c) = u.check.clone() {
            if self.run_unit_check(now, &label, &c, &u.answer, &dir)? != Some(true) {
                return Ok(Err("檢查指令沒有通過已驗證的答案；先修正答案或檢查".into()));
            }
        }
        // Info: (20261219 - Luphia) 前沿檢查（花費記下來，送出時申報補助）
        let from = self.log.len();
        let (attempts, asked) = self.frontier_check(now, &label, &u, None)?;
        let cost: u64 = self.log.events()[from..]
            .iter()
            .filter(|e| e.task.as_deref() == Some(label.as_str()))
            .filter_map(|e| match &e.body {
                EventBody::Infer { cost, .. } => Some(*cost),
                _ => None,
            })
            .sum();
        if asked == 0 {
            return Ok(Err(
                "沒有可用的 Collective 模型 Locutus，前沿檢查延後".into()
            ));
        }
        let Some(kind) = um::frontier_kind(&attempts) else {
            let right = attempts.iter().filter(|a| a.verdict == um::CORRECT).count();
            return Ok(Err(format!(
                "不是前沿或糾錯：Collective 模型 {} 次中答對 {right} 次（或有無法判定的回答），不提交",
                attempts.len()
            )));
        };
        if kind == um::CORRECTION && u.header.errata.trim().is_empty() {
            // Info: (20261219 - Luphia) 糾錯附錯誤登錄簿條目（PLAN §9.7.3）：Collective 模型答錯的紀錄
            let rel = format!("knowledge/model-errata/collective-{template}.md");
            let wrong: Vec<String> = attempts
                .iter()
                .filter(|a| a.verdict == um::WRONG)
                .map(|a| format!("- {}（{}）：{}", a.locutus, a.phrasing, a.answer))
                .collect();
            let page = format!(
                "---\nmodel: {}\nstatus: verified\nderived_from: frontier-check\n---\n# Collective 模型答錯：{}\n\n## 錯誤的回答\n\n{}\n\n## 正確答案\n\n{}\n",
                if self.cfg.collective_model.is_empty() {
                    "collective"
                } else {
                    &self.cfg.collective_model
                },
                u.question.lines().next().unwrap_or(""),
                wrong.join("\n"),
                u.answer
            );
            let p = self.cfg.genome_dir.join(&rel);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(p, page)?;
            u.header.errata = rel;
        }
        u.header.kind = if u.header.kind == um::LOCALE {
            um::LOCALE.into()
        } else {
            kind.into()
        };
        u.header.template = template.clone();
        u.header.frontier = attempts;
        u.header.frontier_locutus = asked;
        u.header.frontier_cost = cost;
        u.header.privacy = "borg-privacy/1 pass".into();
        u.header.contributor = self.cfg.drone_id.clone();
        u.header.base_model = self.cfg.collective_model.clone();
        let out = u.to_markdown();
        let unit = u.header.unit.clone();
        let dir = self.cfg.state_dir.join("outbox");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("{unit}.md")), &out)?;
        self.log.append(
            now,
            Some(id),
            EventBody::Contribution {
                unit: unit.clone(),
                kind: u.header.kind.clone(),
                template,
            },
        )?;
        Ok(Ok(format!(
            "單元 {} 通過貢獻條件與前沿檢查（{}；問了 {} 個 Collective Locutus），已放進 outbox 等待提交。",
            &unit[..16],
            u.header.kind,
            asked
        )))
    }

    /// Info: (20261219 - Luphia) 入門練習的「天」：有鏈上生命狀態時用期數（開發鏈加速時一期短於一天），否則用 UTC 日。
    pub(crate) fn starter_day(&self, now: u64) -> u64 {
        self.last_life
            .as_ref()
            .map(|l| l.epoch)
            .unwrap_or(now / 86_400)
    }

    /// Info: (20261219 - Luphia)
    /// 成熟期的入門練習（`kind: starter`）：只在成熟期內；題目必須是今天依帳戶產生的那幾題，檢查指令用產生
    /// 的那一個（不採信單元裡寫的）；答案通過檢查就放進 outbox，不做前沿檢查（PLAN §5.2）。
    fn contribute_starter(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        mut u: Unit,
    ) -> Result<Result<String, String>, KernelError> {
        use borg_mind::starter;
        if !self.last_life.as_ref().is_some_and(|l| l.maturing()) {
            return Ok(Err(
                "入門練習只在成熟期內計分；成熟期過後要找前沿或糾錯".into()
            ));
        }
        let day = self.starter_day(now);
        let Some(ex) = starter::find(&self.cfg.drone_id, day, &u.question) else {
            return Ok(Err(
                "不是今天的入門練習：`## 問題` 要逐字照抄今天產生的題目".into(),
            ));
        };
        let template =
            sha256(format!("starter\0{}\0{day}", ex.kind).as_bytes()).to_hex()[..16].to_owned();
        let used = self.log.events().iter().any(
            |e| matches!(&e.body, EventBody::Contribution { template: t, .. } if *t == template),
        );
        if used {
            return Ok(Err("這題今天已經交過了".into()));
        }
        let found = self.privacy_scan(state, &u.answer);
        if !found.is_empty() {
            return Ok(Err(format!(
                "隱私掃描沒有通過：含有{}",
                borg_mind::privacy::explain(&found)
            )));
        }
        let action = Action::new(ActionClass::PublicCommit, "data.contribute")
            .with_attr("type", starter::TYPE)
            .with_attr("domain", starter::DOMAIN)
            .with_attr("lang", "zh-TW");
        if let Some(e) = &self.engine {
            if let borg_directive::Verdict::Forbid { rule, .. } =
                e.evaluate(&action, Default::default())
            {
                return Ok(Err(format!("指令禁止這個貢獻（條文 {rule}）")));
            }
        }
        let label = format!("{id}.starter");
        let dir = self.cfg.state_dir.join("frontier").join("verify");
        if self.run_unit_check(now, &label, &ex.check, &u.answer, &dir)? != Some(true) {
            return Ok(Err(
                "答案沒有通過檢查：先在 shell 裡實際跑一次，確認輸出完全相同".into(),
            ));
        }
        u.question = ex.question.clone();
        u.check = Some(ex.check.clone());
        u.header.ty = starter::TYPE.into();
        u.header.domain = starter::DOMAIN.into();
        u.header.license = starter::LICENSE.into();
        u.header.kind = um::STARTER.into();
        u.header.template = template.clone();
        u.header.frontier = vec![];
        u.header.frontier_locutus = 0;
        u.header.frontier_cost = 0;
        u.header.privacy = "borg-privacy/1 pass".into();
        u.header.contributor = self.cfg.drone_id.clone();
        let out = u.to_markdown();
        let unit = u.header.unit.clone();
        let outbox = self.cfg.state_dir.join("outbox");
        std::fs::create_dir_all(&outbox)?;
        std::fs::write(outbox.join(format!("{unit}.md")), &out)?;
        self.log.append(
            now,
            Some(id),
            EventBody::Contribution {
                unit: unit.clone(),
                kind: um::STARTER.into(),
                template,
            },
        )?;
        Ok(Ok(format!(
            "入門練習 {}（{}）通過檢查，已放進 outbox 等待提交。",
            &unit[..16],
            ex.kind
        )))
    }

    /// Info: (20261219 - Luphia)
    /// 依鏈上指定重做前沿檢查（`outbox/recheck/`，`droned unit submit` 放進來的）：合格就更新前沿檢查紀錄並
    /// 放回 outbox（單元編號不變，承諾不用重送）；不再合格的移到 `outbox/rejected/`。回傳處理的數量。
    pub fn recheck_units(&mut self, now: u64) -> Result<usize, KernelError> {
        let outbox = self.cfg.state_dir.join("outbox");
        let dir = outbox.join("recheck");
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        let mut n = 0;
        for f in files {
            let Ok(mut u) = std::fs::read_to_string(&f)
                .map_err(|e| e.to_string())
                .and_then(|m| Unit::parse(&m))
            else {
                continue;
            };
            let des_path = f.with_extension("designated");
            let designated: Vec<String> = std::fs::read_to_string(&des_path)
                .unwrap_or_default()
                .lines()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect();
            if designated.is_empty() {
                continue;
            }
            let label = format!("recheck.{}", &u.header.unit[..16.min(u.header.unit.len())]);
            let from = self.log.len();
            let (attempts, asked) = self.frontier_check(now, &label, &u, Some(&designated))?;
            if (asked as usize) < designated.len() {
                // Info: (20261219 - Luphia) 有指定的 Locutus 不在 Pool 裡或連不上：下次再試
                continue;
            }
            let cost: u64 = self.log.events()[from..]
                .iter()
                .filter(|e| e.task.as_deref() == Some(label.as_str()))
                .filter_map(|e| match &e.body {
                    EventBody::Infer { cost, .. } => Some(*cost),
                    _ => None,
                })
                .sum();
            let name = f.file_name().unwrap_or_default().to_owned();
            let state = f.with_extension("state");
            let target = match um::frontier_kind(&attempts) {
                Some(kind) => {
                    if u.header.kind != um::LOCALE {
                        u.header.kind = kind.into();
                    }
                    u.header.frontier = attempts;
                    u.header.frontier_locutus = asked;
                    u.header.frontier_cost = cost;
                    outbox.clone()
                }
                None => outbox.join("rejected"),
            };
            std::fs::create_dir_all(&target)?;
            std::fs::write(target.join(&name), u.to_markdown())?;
            let _ = std::fs::remove_file(&f);
            let _ = std::fs::remove_file(&des_path);
            if state.exists() {
                let _ = std::fs::rename(&state, target.join(state.file_name().unwrap_or_default()));
            }
            n += 1;
        }
        Ok(n)
    }
}
