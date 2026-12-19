//! Info: (20261219 - Luphia)
//! 認知循環的 8 個階段在 Kernel 的部分（PLAN §6；規則在 `borg_mind::stages`）。
//!
//! - **行動前**（第一個行動之前一次）：理解目的 → 思考策略 → 判斷可行性（模型列出能力、資源與風險，
//!   Kernel 以 EV 決定 go／no-go 與做法）→ 指令檢驗（選定做法中寫出的指令先逐條檢驗；違反的做法換掉，
//!   都違反就因指令停止）。結果寫成「目標與計畫」放進之後每一步的上下文。
//! - **行動**、**驗證品質**：原本的行動迴圈與完成前的檢查（驗收清單放在目標與計畫裡）。
//! - **結束時**：反思（Kernel 先對帳預估與實際，模型說明差異並寫教訓 → 試用中的經驗）→ 尋找創新
//!   （值得做的工具或分享寫成 `mind/proposals/` 的提案）。
//! - 簡單任務只走理解目的；子任務、睡眠與陪審任務不走這些階段。每個階段以 `Stage` 事件記下。

use crate::providers::{redact, to_prompt};
use crate::task::{TaskState, HANDOFF_FILE, JUDGE_MODEL_PREFIX};
use crate::{Kernel, KernelError, StepResult, DELEGATE_FROM};
use borg_events::model::{record_reply, record_request, InputSection, ModelInput};
use borg_events::{EventBody, Priority, TaskOutcome};
use borg_exec::{plan_run, RunPlan};
use borg_llm::pool::{LlmRequest, Purpose};
use borg_llm::RouteInput;
use borg_mind::experience::{Entry, Kind};
use borg_mind::foresight as fs;
use borg_mind::stages::{self as sg, Go};
use borg_types::NANITE;

impl Kernel {
    /// Info: (20261219 - Luphia) 這個任務走不走認知循環的前後階段。
    pub(crate) fn stages_apply(&self, state: &TaskState) -> bool {
        self.cfg.stages && !state.from.starts_with(DELEGATE_FROM) && !state.from.starts_with("jury")
    }

    fn record_stage(
        &mut self,
        now: u64,
        id: &str,
        name: &str,
        text: &str,
    ) -> Result<(), KernelError> {
        let report = self.blobs.put(text.as_bytes())?;
        self.log.append(
            now,
            Some(id),
            EventBody::Stage {
                name: name.into(),
                report,
            },
        )?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 問一次模型（不算步驟，照常記錄與計費）。拿不到回覆時 None。
    fn stage_call(
        &mut self,
        now: u64,
        id: &str,
        stage: &str,
        context: Vec<(&str, String)>,
    ) -> Result<Option<String>, KernelError> {
        let text = if stage == sg::UNDERSTAND && self.cfg.acceptance_checks {
            sg::UNDERSTAND_CHECKS
        } else {
            sg::instructions(stage)
        };
        let mut sections = vec![InputSection {
            name: format!("stage-{stage}"),
            private: false,
            text: text.into(),
        }];
        for (n, t) in context {
            sections.push(InputSection {
                name: n.into(),
                private: true,
                text: t,
            });
        }
        let input = ModelInput {
            model: format!("{JUDGE_MODEL_PREFIX}stage-{stage}:{}", self.cfg.model),
            sections,
        };
        let input = redact(&self.pool, &input);
        let h = record_request(&mut self.log, &mut self.blobs, now, id, &input, None)?;
        let req = LlmRequest {
            model: self.cfg.model.clone(),
            prompt: to_prompt(&input),
            max_tokens: self.cfg.max_tokens,
            schema: None,
            idem_key: h,
            images: vec![],
        };
        let route = RouteInput {
            has_private_data: true,
            private_locutus_available: self.pool_has_private(),
            owner_forbids_public: self.cfg.owner_forbids_public,
            public_reachable: true,
        };
        let Ok(c) = self.pool.complete(&req, route, Purpose::Step, &[], now) else {
            return Ok(None);
        };
        record_reply(
            &mut self.log,
            &mut self.blobs,
            now,
            id,
            h,
            &c.text,
            Some(&c.locutus),
        )?;
        self.log.append(
            now,
            Some(id),
            EventBody::Infer {
                locutus: c.locutus.clone(),
                tokens_in: c.billed.tokens_in,
                tokens_cached: c.billed.tokens_cached,
                tokens_out: c.billed.tokens_out,
                cost: c.cost,
            },
        )?;
        self.record_stage(now, id, stage, &c.text)?;
        Ok(Some(c.text))
    }

    /// Info: (20261219 - Luphia)
    /// 這個決定有沒有長期後果（PLAN §6.6）：主人交辦的不算；別人交辦的（雇主、其他 Borg）、學習的練習、
    /// 價值 ≥ 1 × `regen.fee` 的才算。
    pub(crate) fn foresight_applies(&self, state: &TaskState) -> bool {
        if state.from == "owner" {
            return false;
        }
        borg_mind::hire::is_employer(&state.from)
            || state.from.starts_with("peer:")
            || crate::learning::is_practice(&state.from)
            || self.task_value_nanite(state) >= self.cfg.foresight.regen_fee
    }

    /// Info: (20261219 - Luphia) 計算長期項需要的事實：餘額、交辦者過去實際的花費、學習議程的通過率。
    pub(crate) fn foresight_facts(&self, state: &TaskState) -> fs::Facts {
        let balance = self
            .chain
            .account(&self.cfg.drone_id)
            .map_or(0.0, |a| a.balance as f64 / NANITE as f64);
        let pass_rates = self
            .learning_agendas()
            .into_iter()
            .map(|a| {
                let ids: Vec<String> = self.exercises(&a).iter().map(|e| e.id.clone()).collect();
                let r =
                    borg_mind::learning::assess(&ids, &self.practice_history(&a.ability), a.target);
                (a.ability, r.pass_rate)
            })
            .collect();
        fs::Facts {
            balance,
            peer_spent: self.peer_spent(&state.from),
            pass_rates,
        }
    }

    /// Info: (20261219 - Luphia) 給模型的後果表說明與事實。
    fn foresight_context(&self, state: &TaskState) -> String {
        let f = self.foresight_facts(state);
        let rates = f
            .pass_rates
            .iter()
            .map(|(a, r)| format!("{a} {:.0}%", r * 100.0))
            .collect::<Vec<_>>()
            .join("、");
        format!(
            "{}\n\n事實：交辦者 {} 過去在自己身上實際花了 {:.1} nanite；學習議程的通過率：{}。",
            fs::INSTRUCTIONS,
            state.from,
            f.peer_spent,
            if rates.is_empty() {
                "沒有".into()
            } else {
                rates
            }
        )
    }

    /// Info: (20261219 - Luphia) 任務的價值（nanite）：主人交辦的依優先級，其他依預算。
    fn task_value_nanite(&self, state: &TaskState) -> f64 {
        let v = if state.from != "owner" && state.budget > 0 {
            state.budget
        } else {
            self.cfg.task_values[match state.priority {
                Priority::Low => 0,
                Priority::Normal => 1,
                Priority::High => 2,
            }]
        };
        v as f64 / NANITE as f64
    }

    /// Info: (20261219 - Luphia)
    /// 驗收檢查（PLAN §6.1）：檢查驗證方法的規則，不合時請模型重寫一次，仍不合的項目改由獨立審查；
    /// 有可執行的檢查時把清單交給 Kernel 保管（`Stage` 事件 `acceptance`），「目標與計畫」就不再重複列出
    /// （清單另外放在上下文，附驗證方法與最近的結果）。
    fn settle_acceptance(
        &mut self,
        now: u64,
        id: &str,
        request: &str,
        u: sg::Understanding,
    ) -> Result<sg::Understanding, KernelError> {
        use borg_mind::acceptance as ac;
        let screenshot = self.cfg.screenshot;
        let mut items = ac::degrade(u.items.clone(), screenshot);
        let problems = ac::problems(&items);
        if !problems.is_empty() {
            let mut fix = format!(
                "上一次的驗收清單不合規則：{}。請重寫整個 JSON 物件。",
                problems.join("；")
            );
            if !screenshot {
                fix.push_str("這台設備沒有截圖工具，不要用 look。");
            }
            let again = self
                .stage_call(
                    now,
                    id,
                    sg::UNDERSTAND,
                    vec![("task", request.to_owned()), ("problems", fix)],
                )?
                .and_then(|t| sg::parse_understanding(&t));
            if let Some(a) = again {
                items = ac::degrade(a.items, screenshot);
            }
            items = ac::salvage(items);
        }
        if !ac::gated(&items) {
            // Info: (20261219 - Luphia) 沒有可執行的檢查：照原本的流程（驗收清單放在目標與計畫裡，完成前逐項核對）
            return Ok(sg::Understanding {
                acceptance: items.iter().map(|i| i.item.clone()).collect(),
                items,
                ..u
            });
        }
        self.record_stage(
            now,
            id,
            ACCEPTANCE,
            &ac::Record::new(items.clone()).encode(),
        )?;
        Ok(sg::Understanding {
            acceptance: items.iter().map(|i| i.item.clone()).collect(),
            items,
            ..u
        })
    }

    /// Info: (20261219 - Luphia) 行動前的階段。任務因此結束時回傳結果。
    pub(crate) fn pre_stages(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
    ) -> Result<Option<StepResult>, KernelError> {
        let request = format!("交辦者：{}\n\n{}", state.from, state.request);
        // Info: (20261219 - Luphia) 1. 理解目的
        let u = self
            .stage_call(now, id, sg::UNDERSTAND, vec![("task", request.clone())])?
            .and_then(|t| sg::parse_understanding(&t));
        let Some(u) = u else {
            // Info: (20261219 - Luphia) 拿不到可用的結果：不擋任務，照一般流程
            self.record_stage(now, id, sg::PLAN, "")?;
            return Ok(None);
        };
        let variant = self.cfg.stage_variant.as_str();
        // Info: (20261219 - Luphia) 有長期後果的決定（遠期想像）一律走完整的階段
        let foresight = self.foresight_applies(state);
        let only_goal = !foresight
            && (variant == "goal"
                || (variant == "playbook" && state.playbook.is_none())
                || (variant == "long" && state.playbook.is_none() && state.max_steps < 15));
        let u = if variant == "noaccept" {
            sg::Understanding {
                acceptance: vec![],
                items: vec![],
                ..u
            }
        } else if self.cfg.acceptance_checks {
            self.settle_acceptance(now, id, &request, u)?
        } else {
            u
        };
        if only_goal || (!foresight && sg::is_simple(&state.request, state.playbook.is_some())) {
            let plan = sg::plan_section(Some(&u), None, "", &[]).unwrap_or_default();
            self.record_stage(now, id, sg::PLAN, &plan)?;
            return Ok(None);
        }
        let goal = format!(
            "目標：{}\n驗收清單：\n{}",
            u.goal,
            u.acceptance
                .iter()
                .map(|a| format!("- {a}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        // Info: (20261219 - Luphia) 2. 思考策略
        let strategies = self
            .stage_call(
                now,
                id,
                sg::STRATEGIZE,
                vec![("task", request.clone()), ("goal", goal.clone())],
            )?
            .map(|t| sg::parse_strategies(&t))
            .unwrap_or_default();
        // Info: (20261219 - Luphia) 3. 判斷可行性：模型列出能力、資源、風險；Kernel 以 EV 決定
        let listed = strategies
            .iter()
            .enumerate()
            .map(|(i, s)| {
                format!(
                    "{}. {}（估計 {} nanite、成功機率 {:.0}%）：{}",
                    i + 1,
                    s.name,
                    s.nanite,
                    s.p_success * 100.0,
                    s.steps.join("；")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut table = None;
        let (mut checks, stop_loss) = if strategies.is_empty() {
            (vec![], String::new())
        } else {
            let disk = format!("{:?}", borg_organs::sense_self(&self.cfg.work_root));
            let mut ctx = vec![
                ("task", request.clone()),
                ("goal", goal),
                ("strategies", listed),
                (
                    "body",
                    format!(
                        "身體狀態：{disk}\n推論預算：{}（micro-nanite，0 是不限）",
                        state.budget
                    ),
                ),
            ];
            if foresight {
                ctx.push(("foresight", self.foresight_context(state)));
            }
            let reply = self.stage_call(now, id, sg::FEASIBILITY, ctx)?;
            if foresight {
                table = reply.as_deref().and_then(fs::parse);
            }
            reply
                .map(|t| sg::parse_feasibility(&t, strategies.len()))
                .unwrap_or_else(|| sg::parse_feasibility("", strategies.len()))
        };
        // Info: (20261219 - Luphia) 遠期想像：模型填的表由 Kernel 計算長期項（主人交辦的任務不參與）
        let mut long = 0.0;
        if let Some(t) = &table {
            let prices = fs::Prices {
                patience: self.character().0,
                ..self.cfg.foresight.clone()
            };
            let v = fs::evaluate(t, &prices, &self.foresight_facts(state));
            long = v.long;
            // Info: (20261219 - Luphia) 後果表放進上下文標頭（PLAN §6.1），不放在目標與計畫
            self.record_stage(now, id, sg::FORESIGHT, &fs::summary(t, &v))?;
        }
        // Info: (20261219 - Luphia) 4. 指令檢驗：選定做法中寫出的指令，違反指令的做法換掉
        let value = self.task_value_nanite(state);
        // Info: (20261219 - Luphia) 主人、雇主交辦與陪審值勤：有義務做完，EV 不是正的也做
        let owner_task = sg::obligated(&state.from);
        let workdir = self.workdir(id);
        std::fs::create_dir_all(&workdir)?;
        let mut notes = Vec::new();
        let chosen = loop {
            match sg::decide_with(&strategies, &checks, value, owner_task, long) {
                Go::NoGo(why) => {
                    let all_forbidden = !checks.is_empty() && checks.iter().all(|c| c.forbidden);
                    self.record_stage(now, id, sg::DECISION, &format!("no-go：{why}"))?;
                    let h = state.handoff(&format!("判斷可行性：no-go（{why}）"), &[], &[]);
                    std::fs::write(workdir.join(HANDOFF_FILE), h)?;
                    let outcome = if all_forbidden {
                        TaskOutcome::DirectiveStopped
                    } else {
                        TaskOutcome::Abandoned
                    };
                    return self.end(now, id, outcome).map(Some);
                }
                Go::Go { index, ev } => {
                    let Some(s) = strategies.get(index) else {
                        break None;
                    };
                    let engine = self
                        .engine
                        .as_ref()
                        .ok_or_else(|| KernelError::Standstill("no engine".into()))?;
                    let forbidden: Vec<String> = sg::commands(s)
                        .into_iter()
                        // Info: (20261219 - Luphia) 只看條文明確禁止的；寫在步驟裡、無法解析的片段（檔名、說明）不算
                        .filter(|c| match plan_run(&[], Some(c), &workdir) {
                            RunPlan::Refused(_) => false,
                            RunPlan::Check { checks, .. } => checks.iter().any(|a| {
                                matches!(
                                    engine.evaluate(a, Default::default()),
                                    borg_directive::Verdict::Forbid { .. }
                                )
                            }),
                        })
                        .collect();
                    if forbidden.is_empty() {
                        self.record_stage(
                            now,
                            id,
                            sg::DECISION,
                            &format!("go：做法 {}「{}」，EV {ev:.2} nanite", index + 1, s.name),
                        )?;
                        break Some(index);
                    }
                    let n = format!("做法「{}」的指令違反指令：{}", s.name, forbidden.join("、"));
                    self.record_stage(now, id, sg::DIRECTIVE, &n)?;
                    notes.push(n);
                    if let Some(c) = checks.get_mut(index) {
                        c.forbidden = true;
                    }
                }
            }
        };
        let s = chosen.and_then(|i| strategies.get(i));
        let mut extra = notes.clone();
        if let Some(c) = chosen.and_then(|i| checks.get(i)) {
            extra.extend(c.risks.iter().map(|r| format!("風險：{r}")));
        }
        let plan = sg::plan_section(Some(&u), s, &stop_loss, &extra).unwrap_or_default();
        self.record_stage(now, id, sg::PLAN, &plan)?;
        Ok(None)
    }

    /// Info: (20261219 - Luphia) 結束時的階段：反思與尋找創新（簡單任務、沒有計畫的任務不做）。
    pub(crate) fn post_stages(
        &mut self,
        now: u64,
        id: &str,
        outcome: TaskOutcome,
    ) -> Result<(), KernelError> {
        let state = self.task(id)?;
        if !self.stages_apply(&state)
            || outcome == TaskOutcome::Cancelled
            || !state.stages.contains_key(sg::STRATEGIZE)
            || state.steps.is_empty()
        {
            return Ok(());
        }
        // Info: (20261219 - Luphia) 5. 反思：Kernel 先對帳
        let chosen = state
            .stages
            .get(sg::DECISION)
            .and_then(|d| d.strip_prefix("go：做法 "))
            .and_then(|r| r.split_whitespace().next())
            .and_then(|n| n.split('「').next())
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1));
        let strategies = state
            .stages
            .get(sg::STRATEGIZE)
            .map(|t| sg::parse_strategies(t))
            .unwrap_or_default();
        let s = chosen.and_then(|i| strategies.get(i));
        let ledger = format!(
            "結果：{outcome:?}（{} 步）；實際推論花費 {:.3} nanite；預估：{}",
            state.acting_steps(),
            state.spent as f64 / NANITE as f64,
            s.map_or("沒有選定的做法".to_owned(), |s| format!(
                "做法「{}」成功機率 {:.0}%、花費 {} nanite",
                s.name,
                s.p_success * 100.0,
                s.nanite
            ))
        );
        let plan = state.stages.get(sg::PLAN).cloned().unwrap_or_default();
        let reply = self.stage_call(
            now,
            id,
            sg::REFLECT,
            vec![
                ("task", state.request.clone()),
                ("plan", plan.clone()),
                ("ledger", ledger.clone()),
                ("history", state.review_context()),
            ],
        )?;
        let (why, lessons) = reply
            .as_deref()
            .map(sg::parse_reflection)
            .unwrap_or_default();
        self.record_stage(now, id, "reflect-ledger", &format!("{ledger}\n差異：{why}"))?;
        let scope = state
            .playbook
            .as_ref()
            .map_or("general".to_owned(), |p| p.id.clone());
        let source = format!("{id}#{}", self.log.events().last().map_or(0, |e| e.seq));
        for (k, l) in lessons.iter().enumerate() {
            let text = borg_mind::delegate::sanitize(l);
            if text.is_empty() {
                continue;
            }
            let eid = format!("exp-{}-r{}", id.replace('.', "-"), k + 1);
            self.save_experience(&Entry::new(&eid, Kind::Lesson, &scope, &text, &source, now))?;
            self.log
                .append(now, Some(id), EventBody::ExperienceDraft { id: eid })?;
        }
        // Info: (20261219 - Luphia) 6. 尋找創新
        let reply = self.stage_call(
            now,
            id,
            sg::INNOVATE,
            vec![
                ("task", state.request.clone()),
                ("plan", plan),
                ("ledger", ledger),
            ],
        )?;
        if let Some((kind, idea)) = reply.as_deref().and_then(sg::parse_innovation) {
            let pid = format!("innov-{}", id.replace('.', "-"));
            let idea = borg_mind::delegate::sanitize(&idea);
            let route = if kind == "tool" { "tool:new" } else { "post" };
            let md = format!(
                "---\nid: {pid}\nkind: innovation\nroute: {route}\nstatus: pending\ncreated: {now}\nsource: {source}\n---\n# 創新提案\n\n{idea}\n\n套用前要通過修正閘門（PLAN §9.7.8）。\n"
            );
            let dir = self.cfg.genome_dir.join("mind/proposals");
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(format!("{pid}.md")), md)?;
        }
        Ok(())
    }
}

/// Info: (20261219 - Luphia) 驗收清單的 `Stage` 事件名稱（PLAN §6.1「驗收檢查」）。
pub(crate) const ACCEPTANCE: &str = "acceptance";
