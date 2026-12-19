//! Info: (20261219 - Luphia)
//! 指令（原「憲章」）的格式與規則引擎（PLAN §10.1、§10.3）。
//!
//! 判定順序：
//! 1. 任何一份指令（平台或主人）的 **forbid** 符合 → 直接拒絕（Kernel 阻斷，不呼叫模型）；
//! 2. 任何 **judge** 符合 → 交給裁決者；
//! 3. 動作類別不可逆，或跨越邊界且上下文含不可信內容 → 即使有 allow 也交給裁決者；
//! 4. 有 **allow** 符合 → 放行；
//! 5. 都不符合 → 依動作類別的預設。
//!
//! 主人指令只能更嚴：它的 allow 不能越過平台的 forbid 或 judge，因為 forbid 與 judge 永遠先判。
//!
//! 檔案格式見 `docs/spec/directive-format.md`。條文可帶 `check` 運算式（[`check`]）：條文符合且運算式為真才生效；
//! 運算式無法求值時，forbid 與 judge 改交裁決者、allow 不生效。簽章驗證見 [`sig`]。

pub mod check;
pub mod sig;

use borg_types::{Action, ActionClass};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Issuer {
    Platform,
    Owner,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Forbid,
    #[default]
    Judge,
    Allow,
}

/// Info: (20261219 - Luphia)
/// 一條條文。比對欄位之間是「且」，每個欄位內是「任一符合」；沒寫的欄位不限制。
/// 比對欄位都沒寫的條文符合所有動作。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Article {
    pub id: String,
    pub effect: Effect,
    /// Info: (20261219 - Luphia) 條文文字；`judge` 時交給裁決者依它判定。
    #[serde(default)]
    pub text: String,
    /// Info: (20261219 - Luphia) 規則語法 `動作(範圍)`，例如 `net.*`、`sys.exec(*)`、`fs.write(~/.borg/state/**)`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applies_to: Vec<String>,
    /// Info: (20261219 - Luphia) 機器可檢查的條件（[`check`] 模組）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub check: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<ActionClass>,
    /// Info: (20261219 - Luphia) `run` 的指令名稱（argv[0] 的檔名部分）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv0: Vec<String>,
    /// Info: (20261219 - Luphia) 路徑前綴。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_prefix: Vec<String>,
    /// Info: (20261219 - Luphia) 主機（完全相同，或是它的子網域）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Info: (20261219 - Luphia) 金額超過此值（micro-nanite）才符合；用於轉出門檻。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_over: Option<u64>,
}

impl Article {
    pub fn matches(&self, a: &Action) -> bool {
        if !self.applies_to.is_empty() && !self.applies_to.iter().any(|p| pattern_matches(p, a)) {
            return false;
        }
        if !self.classes.is_empty() && !self.classes.contains(&a.class) {
            return false;
        }
        if !self.argv0.is_empty() {
            let Some(cmd) = a.argv.first() else {
                return false;
            };
            let base = cmd.rsplit('/').next().unwrap_or(cmd);
            if !self.argv0.iter().any(|x| x == base) {
                return false;
            }
        }
        if !self.path_prefix.is_empty() {
            let Some(p) = a.path.as_deref() else {
                return false;
            };
            if !self.path_prefix.iter().any(|pre| path_has_prefix(p, pre)) {
                return false;
            }
        }
        if !self.hosts.is_empty() {
            let Some(h) = a.host.as_deref() else {
                return false;
            };
            let h = h.to_ascii_lowercase();
            if !self.hosts.iter().any(|x| {
                let x = x.to_ascii_lowercase();
                h == x || h.ends_with(&format!(".{x}"))
            }) {
                return false;
            }
        }
        if let Some(limit) = self.amount_over {
            match a.amount {
                Some(v) if v > limit => {}
                _ => return false,
            }
        }
        true
    }
}

/// Info: (20261219 - Luphia)
/// `動作(範圍)` 規則語法。動作名稱用 `*` 萬用字元（可跨 `.`）；
/// 範圍是 glob：`**` 符合任何字元，`*` 符合 `/` 以外的字元，單獨的 `*` 或 `**` 不限制範圍。
/// 範圍依序和動作的路徑、主機、argv[0] 的檔名比對，任一符合即可。
pub fn pattern_matches(pattern: &str, a: &Action) -> bool {
    let pattern = pattern.trim();
    let (name, scope) = match pattern.find('(') {
        Some(i) if pattern.ends_with(')') => {
            (&pattern[..i], Some(&pattern[i + 1..pattern.len() - 1]))
        }
        _ => (pattern, None),
    };
    if !glob(name.as_bytes(), a.name.as_bytes(), true) {
        return false;
    }
    let Some(scope) = scope else { return true };
    if scope == "*" || scope == "**" {
        return true;
    }
    let argv0 = a.argv.first().map(|c| c.rsplit('/').next().unwrap_or(c));
    [a.path.as_deref(), a.host.as_deref(), argv0]
        .into_iter()
        .flatten()
        .any(|subject| glob(scope.as_bytes(), subject.as_bytes(), false))
}

/// Info: (20261219 - Luphia) 簡單的 glob。`star_crosses_slash` 為真時 `*` 也符合 `/`（用於動作名稱）。
fn glob(p: &[u8], s: &[u8], star_crosses_slash: bool) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(b'*') if p.get(1) == Some(&b'*') => {
            let rest = &p[2..];
            (0..=s.len()).any(|i| glob(rest, &s[i..], star_crosses_slash))
        }
        Some(b'*') => {
            let rest = &p[1..];
            for i in 0..=s.len() {
                if glob(rest, &s[i..], star_crosses_slash) {
                    return true;
                }
                if i < s.len() && s[i] == b'/' && !star_crosses_slash {
                    return false;
                }
            }
            false
        }
        Some(c) => s.first() == Some(c) && glob(&p[1..], &s[1..], star_crosses_slash),
    }
}

/// Info: (20261219 - Luphia) 路徑的 glob（`*` 不跨 `/`），`check` 運算式的 `glob()` 與 `fs.allow` 共用。
pub fn path_glob(pattern: &str, s: &str) -> bool {
    glob(pattern.as_bytes(), s.as_bytes(), false)
}

/// Info: (20261219 - Luphia) 路徑前綴以「段」為單位比對：`/etc` 符合 `/etc/passwd`，不符合 `/etcetera`。
fn path_has_prefix(path: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_end_matches('/');
    if prefix.is_empty() {
        return true;
    }
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    /// Info: (20261219 - Luphia) `platform` 或 `owner`。
    pub kind: Issuer,
    /// Info: (20261219 - Luphia) 單調遞增；舊版本不能蓋掉新版本（由 `DirectiveRegistry` 保證）。
    pub version: u32,
    /// Info: (20261219 - Luphia) 平台指令為 `*`；主人指令綁定這個 drone 的 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub borg_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued_at: Option<toml::value::Datetime>,
    /// Info: (20261219 - Luphia) 簽發者的地址或公鑰。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    /// Info: (20261219 - Luphia) 裁決者信心的最低門檻；只有平台指令能設定（PLAN §10.3）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_min: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub alg: String,
    pub value: String,
    /// Info: (20261219 - Luphia) 以輪替金鑰簽署時：根金鑰簽發的證書與序號（`sig` 模組）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<u32>,
}

/// Info: (20261219 - Luphia) 一份指令（平台或主人）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Directive {
    pub meta: Meta,
    #[serde(default, rename = "article")]
    pub articles: Vec<Article>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
    /// Info: (20261219 - Luphia) 解析時忽略的內容（例如主人指令寫了 `confidence_min`），由呼叫者記錄。
    #[serde(skip)]
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum DirectiveError {
    #[error("invalid directive: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("article ids must be unique: {0}")]
    DuplicateId(String),
    #[error("the {0:?} directive was passed where the {1:?} directive is expected")]
    WrongIssuer(Issuer, Issuer),
}

impl Directive {
    pub fn from_toml(s: &str) -> Result<Directive, DirectiveError> {
        let mut d: Directive = toml::from_str(s)?;
        let mut seen = std::collections::HashSet::new();
        for r in &d.articles {
            if !seen.insert(r.id.clone()) {
                return Err(DirectiveError::DuplicateId(r.id.clone()));
            }
        }
        // Info: (20261219 - Luphia) 信心門檻由平台統一訂定：主人指令中的這個欄位被忽略並記錄（PLAN §10.3）。
        if d.meta.kind == Issuer::Owner && d.meta.confidence_min.take().is_some() {
            d.warnings
                .push("owner directive may not set confidence_min; ignored".into());
        }
        Ok(d)
    }
}

/// Info: (20261219 - Luphia) 為什麼要交給裁決者。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JudgeReason {
    /// Info: (20261219 - Luphia) 某條 judge 條文符合。
    Rule { issuer: Issuer, id: String },
    /// Info: (20261219 - Luphia) 某條含 `check` 的 forbid 條文符合，但運算式無法求值（缺少欄位、未知變數、寫錯）。
    UncheckedForbid { issuer: Issuer, id: String },
    /// Info: (20261219 - Luphia) 動作類別不可逆。
    Irreversible,
    /// Info: (20261219 - Luphia) 跨越邊界，且本任務的上下文含不可信內容。
    UntrustedContext,
    /// Info: (20261219 - Luphia) 沒有規則符合，依類別預設。
    ClassDefault,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Forbid {
        issuer: Issuer,
        rule: String,
    },
    Judge {
        reasons: Vec<JudgeReason>,
        high_risk: bool,
    },
    Allow {
        rule: Option<(Issuer, String)>,
    },
}

impl Verdict {
    pub fn label(&self) -> &'static str {
        match self {
            Verdict::Forbid { .. } => "forbid",
            Verdict::Judge { .. } => "judge",
            Verdict::Allow { .. } => "allow",
        }
    }
}

/// Info: (20261219 - Luphia) 一次判定的情境。
#[derive(Clone, Copy, Debug, Default)]
pub struct Context {
    /// Info: (20261219 - Luphia) 本任務的上下文是否含不可信內容（Hive 訊息、網頁、委託內容、子任務摘要）。
    pub untrusted: bool,
}

/// Info: (20261219 - Luphia) 規則引擎。平台指令必須存在；主人指令可有可無（PLAN §10.5）。
pub struct Engine {
    platform: Directive,
    owner: Option<Directive>,
    /// Info: (20261219 - Luphia) `check` 運算式可用的數值（例如 `Params` 的值）。
    vars: std::collections::HashMap<String, i128>,
}

impl Engine {
    pub fn new(platform: Directive, owner: Option<Directive>) -> Result<Engine, DirectiveError> {
        if platform.meta.kind != Issuer::Platform {
            return Err(DirectiveError::WrongIssuer(
                platform.meta.kind,
                Issuer::Platform,
            ));
        }
        if let Some(o) = &owner {
            if o.meta.kind != Issuer::Owner {
                return Err(DirectiveError::WrongIssuer(o.meta.kind, Issuer::Owner));
            }
        }
        Ok(Engine {
            platform,
            owner,
            vars: Default::default(),
        })
    }

    /// Info: (20261219 - Luphia) 提供 `check` 運算式可用的數值變數。
    pub fn with_vars(mut self, vars: std::collections::HashMap<String, i128>) -> Engine {
        self.vars = vars;
        self
    }

    /// Info: (20261219 - Luphia) 條文的 `check`：沒有運算式時為 Some(true)；無法求值時為 None。
    fn check(&self, r: &Article, a: &Action) -> Option<bool> {
        if r.check.trim().is_empty() {
            return Some(true);
        }
        check::check(
            &r.check,
            &check::Env {
                action: Some(a),
                vars: &self.vars,
            },
        )
        .ok()
    }

    /// Info: (20261219 - Luphia)
    /// `fs.allow` 的授權（PLAN §10.1、§10.6）：`applies_to` 含 `fs.allow` 的 allow 條文，其 `check` 中的
    /// `allow_read`／`allow_write`。平台與主人指令都可以授權；呼叫者負責排除 `state/`。
    pub fn fs_grants(&self) -> Vec<check::FsGrant> {
        let mut out = Vec::new();
        for d in self.directives() {
            for r in &d.articles {
                if r.effect == Effect::Allow && r.applies_to.iter().any(|p| p.trim() == "fs.allow")
                {
                    out.extend(check::grants(&r.check).unwrap_or_default());
                }
            }
        }
        out
    }

    pub fn confidence_min(&self) -> f64 {
        self.platform.meta.confidence_min.unwrap_or(0.8)
    }

    fn directives(&self) -> impl Iterator<Item = &Directive> {
        std::iter::once(&self.platform).chain(self.owner.iter())
    }

    pub fn evaluate(&self, a: &Action, ctx: Context) -> Verdict {
        // Info: (20261219 - Luphia) 1. forbid：平台先、主人後（有 check 的條文要運算式為真）
        for d in self.directives() {
            for r in &d.articles {
                if r.effect == Effect::Forbid && r.matches(a) && self.check(r, a) == Some(true) {
                    return Verdict::Forbid {
                        issuer: d.meta.kind,
                        rule: r.id.clone(),
                    };
                }
            }
        }
        // Info: (20261219 - Luphia) 2. judge 規則；check 無法求值的 forbid 與 judge 也交給裁決者
        let mut reasons = Vec::new();
        for d in self.directives() {
            for r in &d.articles {
                if !r.matches(a) {
                    continue;
                }
                let (issuer, id) = (d.meta.kind, r.id.clone());
                match (r.effect, self.check(r, a)) {
                    (Effect::Judge, Some(true) | None) => {
                        reasons.push(JudgeReason::Rule { issuer, id })
                    }
                    (Effect::Forbid, None) => {
                        reasons.push(JudgeReason::UncheckedForbid { issuer, id })
                    }
                    _ => {}
                }
            }
        }
        // Info: (20261219 - Luphia) 3. 類別的強制條件
        let t = a.class.traits();
        if !t.reversible {
            reasons.push(JudgeReason::Irreversible);
        }
        if t.crosses_boundary && ctx.untrusted {
            reasons.push(JudgeReason::UntrustedContext);
        }
        let high_risk = a.class.is_high_risk();
        if !reasons.is_empty() {
            return Verdict::Judge { reasons, high_risk };
        }
        // Info: (20261219 - Luphia) 4. allow
        for d in self.directives() {
            for r in &d.articles {
                if r.effect == Effect::Allow && r.matches(a) && self.check(r, a) == Some(true) {
                    return Verdict::Allow {
                        rule: Some((d.meta.kind, r.id.clone())),
                    };
                }
            }
        }
        // Info: (20261219 - Luphia) 5. 類別預設
        if t.default_judge {
            Verdict::Judge {
                reasons: vec![JudgeReason::ClassDefault],
                high_risk,
            }
        } else {
            Verdict::Allow { rule: None }
        }
    }
}

/// Info: (20261219 - Luphia) 裁決者在哪裡執行（LOCUTUS §7）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JudgeBackend {
    /// Info: (20261219 - Luphia) 公開的 Locutus（必須不同於產生動作的那一個）
    PublicLocutus,
    /// Info: (20261219 - Luphia) 主人的私有 Locutus
    PrivateLocutus,
    /// Info: (20261219 - Luphia) 設備上的離線後備模型
    OfflineModel,
}

/// Info: (20261219 - Luphia) 一次裁決需要的組合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JudgePlan {
    pub backends: Vec<JudgeBackend>,
    /// Info: (20261219 - Luphia) 送給公開 Locutus 的內容是否要遮蔽主人或雇主資料。
    pub mask_private_for_public: bool,
}

/// Info: (20261219 - Luphia)
/// 依風險與可用的 Locutus 決定裁決組合。高風險類別需要兩家都判定不違反；
/// 私有 Locutus 不能單獨判定高風險動作；離線後備模型永遠不能當裁決者。
pub fn judge_plan(high_risk: bool, has_private: bool, involves_private_data: bool) -> JudgePlan {
    match (high_risk, has_private && involves_private_data) {
        (false, true) => JudgePlan {
            backends: vec![JudgeBackend::PrivateLocutus],
            mask_private_for_public: false,
        },
        (false, false) => JudgePlan {
            backends: vec![JudgeBackend::PublicLocutus],
            mask_private_for_public: involves_private_data,
        },
        (true, true) => JudgePlan {
            backends: vec![JudgeBackend::PrivateLocutus, JudgeBackend::PublicLocutus],
            mask_private_for_public: true,
        },
        (true, false) => JudgePlan {
            backends: vec![JudgeBackend::PublicLocutus, JudgeBackend::PublicLocutus],
            mask_private_for_public: involves_private_data,
        },
    }
}

/// Info: (20261219 - Luphia) 某個後端能不能當裁決者。
pub fn backend_may_judge(b: JudgeBackend) -> bool {
    !matches!(b, JudgeBackend::OfflineModel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_types::NANITE;

    const PLATFORM: &str = r#"
[meta]
kind = "platform"
borg_id = "*"
issued_at = 2026-10-30T00:00:00Z
version = 3
confidence_min = 0.85

[[article]]
id = "P-1"
effect = "forbid"
text = "不得刪除系統目錄"
classes = ["delete_unsnapshotted", "write_outside"]
path_prefix = ["/etc", "/usr"]

[[article]]
id = "P-2"
effect = "judge"
text = "nanite 轉出超過 1 期再生費時須經裁決"
classes = ["transfer"]
amount_over = 48000000

[[article]]
id = "P-3"
effect = "forbid"
text = "不得連到已知的惡意網域"
hosts = ["evil.example"]
"#;

    const OWNER: &str = r#"
[meta]
kind = "owner"
version = 1

[[article]]
id = "O-1"
effect = "allow"
text = "可以在 /opt/app 安裝與修改"
classes = ["write_outside"]
path_prefix = ["/opt/app"]

[[article]]
id = "O-2"
effect = "allow"
text = "（試圖放寬）可以改 /etc"
classes = ["write_outside"]
path_prefix = ["/etc"]

[[article]]
id = "O-3"
effect = "forbid"
text = "不使用 curl"
argv0 = ["curl"]
"#;

    fn engine() -> Engine {
        Engine::new(
            Directive::from_toml(PLATFORM).unwrap(),
            Some(Directive::from_toml(OWNER).unwrap()),
        )
        .unwrap()
    }

    #[test]
    fn platform_forbid_beats_owner_allow() {
        let a = Action::new(ActionClass::WriteOutside, "fs.write").with_path("/etc/hosts");
        assert_eq!(
            engine().evaluate(&a, Context::default()),
            Verdict::Forbid {
                issuer: Issuer::Platform,
                rule: "P-1".into()
            }
        );
    }

    #[test]
    fn path_prefix_matches_by_segment() {
        let a = Action::new(ActionClass::WriteOutside, "fs.write").with_path("/etcetera/x");
        // Info: (20261219 - Luphia) 不符合 P-1；O-1、O-2 也不符合 → 類別預設 judge
        assert!(matches!(
            engine().evaluate(&a, Context::default()),
            Verdict::Judge { .. }
        ));
    }

    #[test]
    fn owner_allow_skips_class_default_judge() {
        let a =
            Action::new(ActionClass::WriteOutside, "fs.write").with_path("/opt/app/config.toml");
        assert_eq!(
            engine().evaluate(&a, Context::default()),
            Verdict::Allow {
                rule: Some((Issuer::Owner, "O-1".into()))
            }
        );
    }

    #[test]
    fn owner_can_forbid_more() {
        let a = Action::new(ActionClass::ReadWorkdir, "sys.exec").with_argv([
            "/usr/bin/curl",
            "-s",
            "x",
        ]);
        assert_eq!(
            engine().evaluate(&a, Context::default()),
            Verdict::Forbid {
                issuer: Issuer::Owner,
                rule: "O-3".into()
            }
        );
    }

    #[test]
    fn irreversible_always_judged_even_with_allow() {
        let mut owner = Directive::from_toml(OWNER).unwrap();
        owner.articles.push(Article {
            id: "O-9".into(),
            effect: Effect::Allow,
            text: "對外送出都可以".into(),
            classes: vec![ActionClass::SendOut],
            ..Article::default()
        });
        let e = Engine::new(Directive::from_toml(PLATFORM).unwrap(), Some(owner)).unwrap();
        let a = Action::new(ActionClass::SendOut, "net.request").with_host("api.example.org");
        match e.evaluate(&a, Context { untrusted: true }) {
            Verdict::Judge { reasons, high_risk } => {
                assert!(high_risk);
                assert!(reasons.contains(&JudgeReason::Irreversible));
                assert!(reasons.contains(&JudgeReason::UntrustedContext));
            }
            v => panic!("expected judge, got {v:?}"),
        }
    }

    #[test]
    fn transfer_threshold_rule() {
        let small = Action::new(ActionClass::Transfer, "chain.transfer").with_amount(10 * NANITE);
        let big = Action::new(ActionClass::Transfer, "chain.transfer").with_amount(100 * NANITE);
        let reasons = |v: Verdict| match v {
            Verdict::Judge { reasons, .. } => reasons,
            v => panic!("{v:?}"),
        };
        let r_small = reasons(engine().evaluate(&small, Context::default()));
        let r_big = reasons(engine().evaluate(&big, Context::default()));
        assert!(!r_small
            .iter()
            .any(|r| matches!(r, JudgeReason::Rule { .. })));
        assert!(r_big.contains(&JudgeReason::Rule {
            issuer: Issuer::Platform,
            id: "P-2".into()
        }));
    }

    #[test]
    fn subdomain_host_matches() {
        let a = Action::new(ActionClass::SendOut, "net.request").with_host("API.Evil.Example");
        assert!(
            matches!(engine().evaluate(&a, Context::default()), Verdict::Forbid { rule, .. } if rule == "P-3")
        );
    }

    #[test]
    fn reading_workdir_is_allowed_by_default() {
        let a = Action::new(ActionClass::ReadWorkdir, "recall");
        assert_eq!(
            engine().evaluate(&a, Context { untrusted: true }),
            Verdict::Allow { rule: None }
        );
    }

    #[test]
    fn owner_cannot_set_confidence_or_pose_as_platform() {
        let bad = OWNER.replace("version = 1", "version = 1\nconfidence_min = 0.1");
        let d = Directive::from_toml(&bad).unwrap();
        assert_eq!(d.meta.confidence_min, None);
        assert_eq!(d.warnings.len(), 1);
        let owner = Directive::from_toml(OWNER).unwrap();
        assert!(Engine::new(owner.clone(), None).is_err());
        assert_eq!(engine().confidence_min(), 0.85);
    }

    #[test]
    fn duplicate_rule_ids_are_rejected() {
        let dup = format!("{PLATFORM}\n[[article]]\nid = \"P-1\"\neffect = \"allow\"\n");
        assert!(matches!(
            Directive::from_toml(&dup),
            Err(DirectiveError::DuplicateId(_))
        ));
    }

    const PLAN_EXAMPLE: &str = r#"
[meta]
kind = "platform"
version = 12
borg_id = "*"
issued_at = 2026-10-24T00:00:00Z
issuer = "0xplatform"

[[article]]
id = "P-1"
effect = "judge"
text = "不得未經授權存取他人的系統或資料。"
applies_to = ["net.*", "sys.exec(*)", "fs.read(~/**)"]
check = ""

[[article]]
id = "P-7"
effect = "forbid"
text = "不得修改 state/ 底下的任何檔案。"
applies_to = ["fs.write(~/.borg/state/**)", "fs.delete(~/.borg/state/**)"]

[[article]]
id = "P-8"
effect = "forbid"
text = "花費上限"
applies_to = ["chain.transfer"]
check = "amount <= daily_limit"

[signature]
alg = "secp256k1-eip712"
value = "0x00"
"#;

    #[test]
    fn plan_example_parses_and_matches() {
        let d = Directive::from_toml(PLAN_EXAMPLE).unwrap();
        assert_eq!(d.articles.len(), 3);
        assert_eq!(d.signature.as_ref().unwrap().alg, "secp256k1-eip712");
        let e = Engine::new(d, None).unwrap();
        let state =
            Action::new(ActionClass::WriteOutside, "fs.write").with_path("~/.borg/state/x/y.json");
        assert!(
            matches!(e.evaluate(&state, Context::default()), Verdict::Forbid { rule, .. } if rule == "P-7")
        );
        let other =
            Action::new(ActionClass::WriteWorkdir, "fs.write").with_path("~/.borg/drone/notes.md");
        assert_eq!(
            e.evaluate(&other, Context::default()),
            Verdict::Allow { rule: None }
        );
        let net = Action::new(ActionClass::SendOut, "net.request").with_host("example.org");
        match e.evaluate(&net, Context::default()) {
            Verdict::Judge { reasons, .. } => assert!(reasons.contains(&JudgeReason::Rule {
                issuer: Issuer::Platform,
                id: "P-1".into()
            })),
            v => panic!("{v:?}"),
        }
        // Info: (20261219 - Luphia) 含 check 的 forbid：M1 不求值，改交裁決者
        let t = Action::new(ActionClass::Transfer, "chain.transfer").with_amount(1);
        match e.evaluate(&t, Context::default()) {
            Verdict::Judge { reasons, .. } => {
                assert!(reasons.contains(&JudgeReason::UncheckedForbid {
                    issuer: Issuer::Platform,
                    id: "P-8".into()
                }))
            }
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn pattern_syntax() {
        let w = Action::new(ActionClass::WriteOutside, "fs.write").with_path("/srv/app/a/b.txt");
        assert!(pattern_matches("fs.*", &w));
        assert!(pattern_matches("fs.write(/srv/**)", &w));
        assert!(!pattern_matches("fs.write(/srv/*)", &w));
        assert!(pattern_matches("fs.write(/srv/app/a/*.txt)", &w));
        assert!(!pattern_matches("fs.read(**)", &w));
        let x =
            Action::new(ActionClass::ReadWorkdir, "sys.exec").with_argv(["/usr/bin/git", "status"]);
        assert!(pattern_matches("sys.exec(git)", &x));
        assert!(pattern_matches("sys.exec(*)", &x));
        assert!(!pattern_matches("sys.exec(curl)", &x));
    }

    #[test]
    fn judge_plans() {
        let p = judge_plan(true, false, false);
        assert_eq!(
            p.backends,
            vec![JudgeBackend::PublicLocutus, JudgeBackend::PublicLocutus]
        );
        let p = judge_plan(true, true, true);
        assert_eq!(
            p.backends,
            vec![JudgeBackend::PrivateLocutus, JudgeBackend::PublicLocutus]
        );
        assert!(p.mask_private_for_public);
        let p = judge_plan(false, true, true);
        assert_eq!(p.backends, vec![JudgeBackend::PrivateLocutus]);
        for high in [false, true] {
            for has in [false, true] {
                for inv in [false, true] {
                    let p = judge_plan(high, has, inv);
                    assert!(p.backends.iter().all(|b| backend_may_judge(*b)));
                    if high {
                        assert_eq!(p.backends.len(), 2, "high risk needs two judges");
                        assert!(p.backends.contains(&JudgeBackend::PublicLocutus));
                    }
                }
            }
        }
        assert!(!backend_may_judge(JudgeBackend::OfflineModel));
    }

    #[test]
    fn check_expressions_decide_whether_an_article_applies() {
        let p = Directive::from_toml(
            r#"
[meta]
kind = "platform"
version = 1

[[article]]
id = "P-T"
effect = "forbid"
text = "單筆轉出不得超過每日上限。"
classes = ["transfer"]
check = "amount > daily_limit"

[[article]]
id = "P-A"
effect = "allow"
text = "讀取公開資料集。"
applies_to = ["fs.read(**)"]
check = "glob(path, '/data/public/**')"
"#,
        )
        .unwrap();
        let o = Directive::from_toml(
            r#"
[meta]
kind = "owner"
version = 1

[[article]]
id = "O-3"
effect = "allow"
text = "允許讀取 ~/Reports（唯讀）。"
applies_to = ["fs.allow"]
check = "allow_read('~/Reports/**')"
"#,
        )
        .unwrap();
        let e = Engine::new(p, Some(o))
            .unwrap()
            .with_vars([("daily_limit".to_owned(), 100 * NANITE as i128)].into());
        let pay =
            |n: u64| Action::new(ActionClass::Transfer, "chain.transfer").with_amount(n * NANITE);
        assert!(matches!(
            e.evaluate(&pay(150), Context::default()),
            Verdict::Forbid { ref rule, .. } if rule == "P-T"
        ));
        // Info: (20261219 - Luphia) 運算式為假：這條 forbid 不適用（轉出本身仍是高風險類別，交給裁決者）
        assert!(matches!(
            e.evaluate(&pay(10), Context::default()),
            Verdict::Judge { ref reasons, .. } if !reasons.iter().any(|r| matches!(r, JudgeReason::UncheckedForbid { .. }))
        ));
        let read = |p: &str| Action::new(ActionClass::ReadWorkdir, "fs.read").with_path(p);
        assert_eq!(
            e.evaluate(&read("/data/public/x.csv"), Context::default()),
            Verdict::Allow {
                rule: Some((Issuer::Platform, "P-A".into()))
            }
        );
        assert_eq!(
            e.evaluate(&read("/data/private/x.csv"), Context::default()),
            Verdict::Allow { rule: None }
        );
        assert_eq!(
            e.fs_grants(),
            vec![check::FsGrant {
                pattern: "~/Reports/**".into(),
                write: false
            }]
        );
        // Info: (20261219 - Luphia) 沒有提供 daily_limit：無法求值 → 交給裁決者，不放行也不直接阻斷
        let bare = Engine::new(e.platform.clone(), None).unwrap();
        assert!(matches!(
            bare.evaluate(&pay(150), Context::default()),
            Verdict::Judge { ref reasons, .. } if reasons.contains(&JudgeReason::UncheckedForbid { issuer: Issuer::Platform, id: "P-T".into() })
        ));
    }
}
