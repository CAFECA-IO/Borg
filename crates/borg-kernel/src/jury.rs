//! Info: (20261219 - Luphia)
//! 陪審在 Kernel 的部分（PLAN §9.6.4；CHAIN.md §4.10；規則在 `borg_mind::jury`；M6 第 2 段）。
//!
//! - **案件**：droned 發現自己被抽中、還沒投票時，把案件寫進 `state/jury/inbox/<案件>.toml`（含單元原文與
//!   貢獻者其他單元的問題）。心跳時 Kernel 收下：
//!   - **迴避**：不是抽樣審核（委託爭議在第 3 段、檢舉在 Hive H3）、主人禁止 `data.contribute`、或與貢獻者
//!     有進行中的往來（`peer:<貢獻者>` 交辦的任務還沒結束；PEER-TRUST §8 的私人迴避）時，寫
//!     `state/jury/recuse/<案件>`，droned 以 `recuse` 讓協定重抽一位（不押保證金、不降權）。
//!   - 否則先執行**標準檢查**（確定性，不呼叫模型）：`data-rules`（內容雜湊、訓練價值的排除規則、個資）、
//!     `data-verify`（在沙箱以單元的檢查指令重跑答案；前沿檢查記為答錯的回答必須不通過）、`data-dedup`
//!     （與貢獻者其他單元的近似重複）、`data-lang`（簡體字、臺灣用語、語言）；再開陪審任務（交辦者
//!     `duty:jury:<案件>`：值勤，排在其他任務前面、紅色警戒不暫停、上下文不放對象摘要），單元原文放進
//!     工作目錄的 `unit.md`。
//! - **結論**：模型以 `tool verdict <檔案>` 交出結論；Kernel 檢查格式後寫進 `state/jury/verdicts/<案件>.md`，
//!   droned 在期限內送出 `attest` 並把結論公開在自己的資料集倉庫。
//! - **結案**：droned 寫 `state/jury/results/<案件>.toml`（自己的票與最終結論），Kernel 記 `Jury` 事件。
//!
//! 單元的檢查指令是別人寫的程式：只在沙箱執行，並經過指令與行動管線（和模型提出的指令一樣）。

use crate::task::TaskState;
use crate::{lexical, Kernel, KernelError};
use borg_events::EventBody;
use borg_mind::jury::{self as jm, Case, Check};
use borg_mind::unit::{self as um, Unit};
use borg_types::sha256;
use std::path::Path;

const FAIL: &str = "不通過";
const PASS: &str = "通過";
const NOTE: &str = "注意";
const UNABLE: &str = "無法執行";

impl Kernel {
    fn jury_dir(&self, sub: &str) -> std::path::PathBuf {
        self.cfg.state_dir.join("jury").join(sub)
    }

    fn jury_log(
        &mut self,
        now: u64,
        task: Option<&str>,
        case: u64,
        action: &str,
        detail: String,
        findings: Option<borg_types::Hash32>,
    ) -> Result<(), KernelError> {
        self.log.append(
            now,
            task,
            EventBody::Jury {
                case,
                action: action.into(),
                detail,
                findings,
            },
        )?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 心跳時收下 droned 放進 inbox 的案件與結案結果。
    pub(crate) fn take_jury_cases(&mut self, now: u64) -> Result<(), KernelError> {
        let inbox = self.jury_dir("inbox");
        let mut files: Vec<_> = std::fs::read_dir(&inbox)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        files.sort();
        for f in files {
            let text = std::fs::read_to_string(&f)?;
            let Ok(case) = Case::parse(&text) else {
                std::fs::rename(&f, f.with_extension("bad"))?;
                continue;
            };
            let from = format!("{}{}", jm::JURY_FROM, case.case);
            let started = self
                .log
                .events()
                .iter()
                .any(|e| matches!(&e.body, EventBody::TaskStart { from: f, .. } if *f == from));
            let cases = self.jury_dir("cases");
            std::fs::create_dir_all(&cases)?;
            std::fs::rename(&f, cases.join(format!("{}.toml", case.case)))?;
            if started {
                continue;
            }
            if let Some(why) = self.jury_recusal(&case) {
                let dir = self.jury_dir("recuse");
                std::fs::create_dir_all(&dir)?;
                std::fs::write(dir.join(case.case.to_string()), format!("{why}\n"))?;
                self.jury_log(now, None, case.case, "recused", why, None)?;
                continue;
            }
            if case.kind == jm::KIND_COMMISSION {
                self.open_commission_case(now, &case, &from)?;
                continue;
            }
            let report = jm::report(&self.jury_checks(now, &case)?);
            let request = jm::request(&case, &report);
            let id = self.create_task(now, &request, &from, Some(24), None)?;
            if !case.unit.is_empty() {
                std::fs::write(self.workdir(&id).join("unit.md"), &case.unit)?;
            }
            self.jury_log(now, Some(&id), case.case, "assigned", id.clone(), None)?;
        }
        // Info: (20261219 - Luphia) 結案：自己的票與最終結論
        let results = self.jury_dir("results");
        let mut done: Vec<_> = std::fs::read_dir(&results)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        done.sort();
        for f in done {
            if let Ok(r) = jm::Closed::parse(&std::fs::read_to_string(&f)?) {
                let agreed = if r.vote == 0 {
                    "沒有投票".to_owned()
                } else if r.vote == r.outcome {
                    "與最終結論一致".to_owned()
                } else {
                    "與最終結論不同".to_owned()
                };
                let detail = format!(
                    "投 {}，最終 {}（{agreed}）",
                    jm::option_name(r.vote),
                    jm::option_name(r.outcome)
                );
                self.jury_log(now, None, r.case, "closed", detail, None)?;
            }
            std::fs::remove_file(&f)?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 委託爭議：交付的檔案放進工作目錄 `delivered/`、重跑說明的驗收指令，再開陪審任務。
    fn open_commission_case(
        &mut self,
        now: u64,
        case: &Case,
        from: &str,
    ) -> Result<(), KernelError> {
        let files = self.jury_dir("files").join(case.case.to_string());
        if case.hire != 0 {
            let id = self.create_task(now, &jm::hire_request(case), from, Some(24), None)?;
            let wd = self.workdir(&id);
            std::fs::write(wd.join("spec.md"), &case.spec)?;
            if files.is_dir() {
                copy_tree(&files, &wd.join("delivered"))?;
            }
            return self.jury_log(now, Some(&id), case.case, "assigned", id.clone(), None);
        }
        let mut report = Vec::new();
        let spec = borg_mind::commission::Spec::parse(&case.spec);
        let scratch = self.jury_dir("review").join(case.case.to_string());
        let _ = std::fs::remove_dir_all(&scratch);
        match (&spec, files.is_dir()) {
            (Ok(s), true) => {
                copy_tree(&files, &scratch)?;
                let genome = self.cfg.genome_dir.clone();
                for (i, c) in s.header.checks.iter().enumerate() {
                    let r = self.rerun_output(
                        now,
                        &format!("jury-{}.check{i}", case.case),
                        c,
                        &scratch,
                        &genome,
                    )?;
                    report.push(Check {
                        tool: "data-verify",
                        result: match &r {
                            Some((true, _)) => PASS,
                            Some((false, _)) => FAIL,
                            None => UNABLE,
                        },
                        detail: format!(
                            "`{c}`{}",
                            match r {
                                Some((false, out)) => format!(
                                    "：{}",
                                    out.trim().chars().take(200).collect::<String>()
                                ),
                                _ => String::new(),
                            }
                        ),
                    });
                }
                for f in &s.header.deliver {
                    if !scratch.join(f).is_file() {
                        report.push(Check {
                            tool: "data-rules",
                            result: FAIL,
                            detail: format!("說明要求的檔案 {f} 沒有交付"),
                        });
                    }
                }
            }
            (Err(e), _) => report.push(Check {
                tool: "data-rules",
                result: UNABLE,
                detail: format!("說明看不懂：{e}"),
            }),
            _ => report.push(Check {
                tool: "data-rules",
                result: UNABLE,
                detail: format!("取不到交付的檔案：{}", case.fetch_error),
            }),
        }
        let _ = std::fs::remove_dir_all(&scratch);
        let request = jm::commission_request(case, &jm::report(&report));
        let id = self.create_task(now, &request, from, Some(24), None)?;
        let wd = self.workdir(&id);
        std::fs::write(wd.join("spec.md"), &case.spec)?;
        if files.is_dir() {
            copy_tree(&files, &wd.join("delivered"))?;
        }
        self.jury_log(now, Some(&id), case.case, "assigned", id.clone(), None)
    }

    /// Info: (20261219 - Luphia) 要迴避的原因；不必迴避時 None。
    fn jury_recusal(&self, case: &Case) -> Option<String> {
        let commission =
            case.kind == jm::KIND_COMMISSION && (case.commission != 0 || case.hire != 0);
        if case.kind != jm::KIND_AUDIT && !commission {
            return Some(format!(
                "案件種類 {}：目前審抽樣審核與委託爭議（雇用爭議在 M6 第 4 段、檢舉在 Hive H3）",
                case.kind
            ));
        }
        if !self.contribute_allowed() {
            return Some("主人禁止 data.contribute：陪審也不參與".into());
        }
        let mut parties: Vec<String> = case.parties.clone();
        if !case.contributor.is_empty() {
            parties.push(case.contributor.clone());
        }
        let peers: Vec<String> = parties
            .iter()
            .map(|p| format!("{}{}", crate::peers::PEER_FROM, p.to_lowercase()))
            .collect();
        let busy = self.active_tasks().iter().any(|t| {
            self.task(t)
                .is_ok_and(|s| peers.contains(&s.from.to_lowercase()))
        });
        busy.then(|| "與當事人有進行中的往來（私人迴避）".into())
    }

    /// Info: (20261219 - Luphia) 標準檢查（PLAN §9.6.4 的標準工具；確定性，不呼叫模型）。
    fn jury_checks(&mut self, now: u64, case: &Case) -> Result<Vec<Check>, KernelError> {
        let mut out = Vec::new();
        if case.unit.is_empty() {
            out.push(Check {
                tool: "data-rules",
                result: UNABLE,
                detail: format!("取不到單元原文：{}", case.fetch_error),
            });
            return Ok(out);
        }
        let u = match Unit::parse(&case.unit) {
            Ok(u) => u,
            Err(e) => {
                out.push(Check {
                    tool: "data-rules",
                    result: FAIL,
                    detail: format!("單元的格式錯誤：{e}"),
                });
                return Ok(out);
            }
        };
        // Info: (20261219 - Luphia) data-rules
        let mut rules = Vec::new();
        let h = u.hash();
        if !case.subject.eq_ignore_ascii_case(&h) {
            rules.push(format!(
                "內容雜湊 {} 與案件的單元編號 {} 不符",
                &h[..16.min(h.len())],
                &case.subject[..16.min(case.subject.len())]
            ));
        }
        for x in um::exclusions(&u, false) {
            rules.push(format!("沒有訓練價值：{}", x.label()));
        }
        let text = format!("{}\n{}", u.question, u.answer);
        let pii = borg_mind::privacy::scan(
            &text,
            &borg_mind::privacy::Sources {
                owner: vec![],
                secrets: vec![],
            },
        );
        if !pii.is_empty() {
            rules.push(format!("含有{}", borg_mind::privacy::explain(&pii)));
        }
        out.push(Check {
            tool: "data-rules",
            result: if rules.is_empty() { PASS } else { FAIL },
            detail: if rules.is_empty() {
                "內容雜湊相符；沒有命中排除規則與個資".into()
            } else {
                rules.join("；")
            },
        });
        // Info: (20261219 - Luphia) data-verify
        let label = format!("jury-{}", case.case);
        let dir = self.jury_dir("verify").join(case.case.to_string());
        match u.check.clone() {
            Some(check) => {
                let ok = self.run_unit_check(now, &label, &check, &u.answer, &dir)?;
                let mut detail = vec![match ok {
                    Some(true) => "以單元的檢查指令重跑答案：通過".to_owned(),
                    Some(false) => "以單元的檢查指令重跑答案：沒有通過".to_owned(),
                    None => "檢查指令無法在沙箱執行（被規則擋下或需要裁決）".to_owned(),
                }];
                let mut bad_wrong = false;
                for a in u
                    .header
                    .frontier
                    .iter()
                    .filter(|a| a.verdict == um::WRONG)
                    .take(3)
                {
                    let l = format!("{label}.w{}", &sha256(a.answer.as_bytes()).to_hex()[..8]);
                    if self.run_unit_check(now, &l, &check, &a.answer, &dir)? == Some(true) {
                        bad_wrong = true;
                        detail.push(format!(
                            "前沿檢查記為答錯的回答（{}，{}）其實通過檢查：糾錯不成立",
                            a.locutus, a.phrasing
                        ));
                    }
                }
                let result = match ok {
                    Some(true) if !bad_wrong => PASS,
                    None => UNABLE,
                    _ => FAIL,
                };
                out.push(Check {
                    tool: "data-verify",
                    result,
                    detail: detail.join("；"),
                });
            }
            None => out.push(Check {
                tool: "data-verify",
                result: NOTE,
                detail: format!(
                    "沒有檢查指令（判定方式 {}；來源 {}）：要自己查證答案",
                    if u.header.verification.judge.is_empty() {
                        "未寫"
                    } else {
                        &u.header.verification.judge
                    },
                    if u.header.sources.is_empty() {
                        "未附".to_owned()
                    } else {
                        u.header.sources.join("、")
                    }
                ),
            }),
        }
        // Info: (20261219 - Luphia) data-dedup
        let others: Vec<(String, String)> = case
            .others
            .iter()
            .filter(|(id, _)| !id.eq_ignore_ascii_case(&case.subject))
            .cloned()
            .collect();
        out.push(match jm::nearest(&u.question, &others) {
            Some((id, s)) if s >= jm::NEAR_DUPLICATE => Check {
                tool: "data-dedup",
                result: FAIL,
                detail: format!(
                    "與貢獻者的單元 {} 近似重複（相似度 {s:.2}）",
                    &id[..16.min(id.len())]
                ),
            },
            Some((_, s)) => Check {
                tool: "data-dedup",
                result: PASS,
                detail: format!(
                    "與貢獻者其他 {} 個單元比對，最高相似度 {s:.2}",
                    others.len()
                ),
            },
            None => Check {
                tool: "data-dedup",
                result: PASS,
                detail: "貢獻者沒有其他單元可以比對".into(),
            },
        });
        // Info: (20261219 - Luphia) data-lang
        let mut lang = Vec::new();
        let mut lang_fail = false;
        if !["zh-TW", "en"].contains(&u.header.lang.as_str()) {
            lang_fail = true;
            lang.push(format!(
                "語言 {}：只收繁體中文（zh-TW）與英文",
                u.header.lang
            ));
        }
        let simp = borg_memory::tw::simplified(&text);
        if !simp.is_empty() {
            lang_fail = true;
            lang.push(format!(
                "簡體字：{}",
                simp.iter().take(10).collect::<String>()
            ));
        }
        let terms = borg_memory::tw::check(&text);
        if !terms.is_empty() {
            lang.push(format!(
                "中國大陸用語：{}",
                terms
                    .iter()
                    .take(5)
                    .map(|f| format!("{}（臺灣用語：{}）", f.term, f.suggest))
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        out.push(Check {
            tool: "data-lang",
            result: if lang_fail {
                FAIL
            } else if lang.is_empty() {
                PASS
            } else {
                NOTE
            },
            detail: if lang.is_empty() {
                "繁體中文或英文，沒有簡體字與中國大陸用語".into()
            } else {
                lang.join("；")
            },
        });
        Ok(out)
    }

    /// Info: (20261219 - Luphia) `tool verdict <檔案>`：收下陪審任務的結論。回傳給模型的說明。
    pub(crate) fn jury_verdict(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        workdir: &Path,
        file: &str,
    ) -> Result<Result<String, String>, KernelError> {
        let Some(case_no) = jm::case_of(&state.from) else {
            return Ok(Err("只有陪審任務可以交結論".into()));
        };
        let path = lexical(&workdir.join(file));
        if !path.starts_with(lexical(workdir)) {
            return Ok(Err("結論檔必須在任務工作目錄內".into()));
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => return Ok(Err(format!("{file}：{e}"))),
        };
        let kind = std::fs::read_to_string(self.jury_dir("cases").join(format!("{case_no}.toml")))
            .ok()
            .and_then(|t| Case::parse(&t).ok())
            .map_or(jm::KIND_AUDIT, |c| c.kind);
        let v = match jm::parse_verdict_for(kind, &text) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let dir = self.jury_dir("verdicts");
        let out = dir.join(format!("{case_no}.md"));
        let sent = dir.join("sent").join(format!("{case_no}.md"));
        if out.exists() || sent.exists() {
            return Ok(Err(format!("案件 #{case_no} 的結論已經交出")));
        }
        let case = std::fs::read_to_string(self.jury_dir("cases").join(format!("{case_no}.toml")))
            .ok()
            .and_then(|t| Case::parse(&t).ok())
            .unwrap_or(Case {
                case: case_no,
                ..Default::default()
            });
        let md = jm::verdict_markdown(&case, &v);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&out, &md)?;
        let h = self.blobs.put(md.as_bytes())?;
        self.jury_log(
            now,
            Some(id),
            case_no,
            "verdict",
            jm::option_name_of(kind, v.option).into(),
            Some(h),
        )?;
        Ok(Ok(format!(
            "已收下案件 #{case_no} 的結論 {}（{} 項發現）；droned 會在期限內送出 attest、押 {} nanite，並公開結論。",
            jm::option_name_of(kind, v.option),
            v.findings.len(),
            case.bond as f64 / 1_000_000.0
        )))
    }
}

/// Info: (20261219 - Luphia) 複製目錄（只有一般檔案與子目錄）。
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        let t = to.join(e.file_name());
        if p.is_dir() {
            copy_tree(&p, &t)?;
        } else if p.is_file() {
            std::fs::copy(&p, &t)?;
        }
    }
    Ok(())
}
