/**
 * Info: (20261219 - Luphia)
 * Borg pages of the explorer (docs/spec/explorer-borg.md, phases 1–3). Loaded as /ext.js before the
 * explorer's own script: this file only registers; the pages run later and use the explorer's
 * helpers ($app, api, esc, tr, num, nanite, short, copyBtn, kv, every, ago, bLink).
 */
(() => {
  const ICON = `<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4" width="16" height="16" rx="1.5"/><path d="M4 9.3h16M4 14.7h16M9.3 4v16M14.7 4v16"/></svg>`;
  EXT.nav.push({ page: "borg", href: "/borg", icon: ICON, zh: "Borg", en: "Borg" });

  const STYLE = `
.bg-tabs { display: flex; gap: 4px; flex-wrap: wrap; align-items: center; margin: 0 0 16px; }
.bg-split .side table.kv td:first-child { width: auto; white-space: nowrap; }
h1 .mono { overflow-wrap: anywhere; word-break: break-all; }
.bg-tabs a, .bg-tabs span { padding: 7px 13px; border-radius: 8px; color: var(--muted); font-weight: 600; white-space: nowrap; }
.bg-tabs a.on { color: var(--text); background: var(--accent-soft); }
.bg-tabs a:hover { text-decoration: none; color: var(--text); }
.bg-tabs span { opacity: .65; }
.bg-tabs .badge { margin-left: 4px; font-weight: 600; }
.bg-split { display: flex; flex-wrap: wrap; gap: 16px; align-items: flex-start; }
.bg-split > .main { flex: 999 1 560px; min-width: 0; }
.bg-split > .side { flex: 1 1 340px; min-width: 0; }
.bg-scroll { overflow-x: auto; }
.bg-bars { display: flex; align-items: flex-end; gap: 6px; height: 140px; border-bottom: 1px solid var(--line); position: relative; padding: 0 4px; }
.bg-bars .bar { flex: 1; min-width: 6px; border-radius: 3px 3px 0 0; background: var(--accent); }
.bg-bars .bar.low { background: var(--warn); }
.bg-bars .line { position: absolute; left: 0; right: 0; border-top: 1px dashed var(--warn); }
.bg-axis { display: flex; gap: 6px; padding: 4px 4px 0; font-size: 11px; color: var(--muted); }
.bg-axis span { flex: 1; min-width: 6px; text-align: center; }
.bg-note { padding: 10px 16px; border-top: 1px solid var(--line); font-size: 13px; }
.bg-formula { margin: 6px 0; padding: 8px 10px; border-radius: 8px; background: var(--code); }
.bg-sub { display: flex; gap: 4px; flex-wrap: wrap; margin: 16px 0 12px; border-bottom: 1px solid var(--line); }
.bg-sub button { background: none; border: 0; border-bottom: 2px solid transparent; padding: 8px 12px; color: var(--muted); font: inherit; font-weight: 600; cursor: pointer; white-space: nowrap; }
.bg-sub button.on { color: var(--text); border-bottom-color: var(--accent); }
.bg-flow { display: flex; flex-wrap: wrap; gap: 6px; padding: 14px 16px; }
.bg-flow span { padding: 4px 10px; border-radius: 999px; background: var(--code); color: var(--muted); font-size: 13px; }
.bg-flow span.done { background: var(--accent-soft); color: var(--text); }
.bg-flow span.now { background: var(--accent); color: #fff; }
.bg-text { margin: 0; padding: 14px 16px; white-space: pre-wrap; overflow-wrap: anywhere; font-size: 14px; line-height: 1.6; }
.bg-text ol { margin: 0; padding-left: 22px; } .bg-text li { margin: 4px 0; }
.bg-diff { margin: 0; padding: 8px 0; font-size: 13px; line-height: 1.55; overflow-x: auto; }
.bg-diff div { padding: 0 16px; white-space: pre-wrap; overflow-wrap: anywhere; }
.bg-diff .add { background: color-mix(in srgb, var(--ok) 14%, transparent); }
.bg-diff .del { background: color-mix(in srgb, var(--bad) 14%, transparent); text-decoration: line-through; color: var(--muted); }
@media (max-width: 700px) { .bg-hide { display: none; } section[data-t] .card-h { flex-wrap: wrap; row-gap: 4px; } .bg-tabs, .bg-sub { flex-wrap: nowrap; overflow-x: auto; margin-left: -16px; margin-right: -16px; padding: 0 16px; } }`;
  let styled = false;
  const style = () => {
    if (styled) return;
    styled = true;
    document.head.insertAdjacentHTML("beforeend", `<style>${STYLE}</style>`);
  };

  const ZERO = "0x0000000000000000000000000000000000000000";
  const N = 10n ** 18n;
  const big = (v) => { try { return BigInt(v ?? 0); } catch (_) { return 0n; } };
  const nn = (v, d = 2) => nanite(v, d);
  const pct = (a, b) => (b > 0n ? Number((a * 1000n) / b) / 10 : 0);
  const dLink = (a) => `<a class="mono" href="/borg/drone/${a}" title="${esc(a)}">${esc(short(a, 6, 4))}</a>`;
  const oLink = (a) => a && a !== ZERO ? `<a class="mono" href="/borg/owner/${a}" title="${esc(a)}">${esc(short(a, 6, 4))}</a>` : `<span class="muted">${tr("無主", "none")}</span>`;
  const raw = (a) => `<a class="muted" href="/address/${a}" title="${esc(tr("一般的地址頁", "Address page"))}">↗</a>`;
  const STATUS = { 1: ["warn", "已登記", "registered"], 2: ["ok", "存活", "alive"], 3: ["bad", "死亡", "dead"], 4: ["warn", "凍結", "frozen"] };
  const statusBadge = (s, maturing) => {
    const [c, zh, en] = STATUS[s] || ["", "未登記", "not registered"];
    return `<span class="badge ${c}">${tr(zh, en)}</span>` + (maturing ? ` <span class="badge acc">${tr("成熟期", "maturing")}</span>` : "");
  };
  const score = (half, need) => {
    const have = Number(half) / 2;
    return `<span class="${have >= Number(need) ? "" : "muted"}" style="color:var(--${have >= Number(need) ? "ok" : "warn"})">${have} / ${need}</span>`;
  };
  const runway = (r) => (r === null || r === undefined ? "—" : `<span style="color:var(--${r < 2 ? "bad" : r < 7 ? "warn" : "ok"})">${r.toFixed(1)} ${tr("期", "epochs")}</span>`);
  const deposit = (d) => {
    const locked = big(d.locked), redeemed = big(d.redeemed);
    if (locked === 0n) return `<span class="muted">${tr("沒有通道", "no channel")}</span>`;
    return `${nn(locked - redeemed)} <span class="muted">/ ${nn(locked)}</span>`;
  };
  const SEP = () => tr("、", ", ");
  const stat = (k, v, s) => `<div class="card stat"><div class="k">${k}</div><div class="v">${v}</div>${s ? `<div class="s">${s}</div>` : ""}</div>`;

  function tabs(on) {
    const t = [["", "總覽", "Overview"], ["drones", "drone", "Drones"], ["economy", "經濟", "Economy"], ["locutus", "Locutus 與模型", "Locutus & models"], ["market", "委託與雇用", "Commissions"], ["jury", "陪審", "Jury"], ["directives", "指令", "Directives"], ["vinculum", "Vinculum", "Vinculum"]];
    return `<nav class="bg-tabs" aria-label="Borg">${t.map(([p, zh, en]) => `<a href="/borg${p ? "/" + p : ""}" class="${on === p ? "on" : ""}">${tr(zh, en)}</a>`).join("")}</nav>`;
  }

  // Info: (20261219 - Luphia) ---------- labels (borg_protocol: commission, hire, jury) ----------
  const COMMISSION = { 1: ["acc", "公開", "open"], 2: ["warn", "已承接", "taken"], 3: ["warn", "已交付", "delivered"], 4: ["ok", "已驗收", "completed"], 5: ["bad", "已退件", "rejected"], 6: ["bad", "爭議中", "disputed"], 7: ["", "已取消", "cancelled"], 8: ["ok", "已裁定", "resolved"] };
  const HIRE = { 1: ["acc", "邀約中", "offered"], 2: ["ok", "雇用中", "active"], 3: ["", "已結束", "ended"], 4: ["", "已撤回", "withdrawn"] };
  const CASE_KIND = { 1: ["抽樣審核", "audit"], 2: ["委託爭議", "commission dispute"], 3: ["惡意指控", "bad faith"], 4: ["檢舉", "report"], 5: ["Locutus 詐欺", "Locutus fraud"] };
  const CASE_STATUS = { 1: ["warn", "審理中", "open"], 2: ["acc", "已裁定（可上訴）", "decided"], 3: ["ok", "結案", "closed"] };
  const INCIDENT = { 1: ["標記", "flag"], 2: ["惡意", "bad faith"], 3: ["詐欺", "fraud"] };
  // Info: (20261219 - Luphia) What each option means, by case kind (jury.rs): a commission dispute gives the provider 0–100%.
  const outcomeText = (kind, o) => {
    if (!o) return tr("沒有結論", "no finding");
    if (kind === 2) return `${tr("承接方得", "provider gets")} ${(o - 1) * 25}%`;
    if (kind === 1 || kind === 4) return [null, tr("通過", "accept"), tr("退回", "reject"), tr("標記", "flag")][o] || o;
    if (kind === 3) return [null, tr("不成立", "no"), tr("惡意", "bad faith")][o] || o;
    return [null, tr("不成立", "no"), tr("成立", "upheld")][o] || o;
  };
  const badge = (map, v) => { const [c, zh, en] = map[v] || ["", "?", String(v)]; return `<span class="badge ${c}">${tr(zh, en)}</span>`; };
  const anyLink = (a) => (!a || a === ZERO ? `<span class="muted">—</span>` : dLink(a));
  const cLink = (id) => `<a href="/borg/commission/${id}">#${id}</a>`;
  const caseLink = (id) => `<a href="/borg/case/${id}">#${id}</a>`;
  const caseKind = (k) => { const [zh, en] = CASE_KIND[k] || ["?", "?"]; return tr(zh, en); };
  const REPO_KIND = { 1: ["基因組", "genome"], 2: ["套件", "package"], 3: ["資料集", "dataset"], 4: ["模型", "model"], 5: ["程式", "code"] };
  const repoKind = (k) => { const [zh, en] = REPO_KIND[k] || ["?", "?"]; return tr(zh, en); };
  const rLink = (id, name) => `<a class="mono" href="/borg/repo/${id}" title="${esc(id)}">${name ? esc(name) : esc(short(id, 8, 6))}</a>`;
  const uLink = (id) => `<a class="mono" href="/borg/unit/${id}" title="${esc(id)}">${esc(short(id, 8, 6))}</a>`;
  const hash = (h) => (/^0x0+$/.test(h || "") ? `<span class="muted">—</span>` : `<span class="mono break">${esc(h)}</span>`);
  const empty = (t) => `<div class="empty">${t || "—"}</div>`;
  const pager = (base, page, d) => (d.total > d.perPage ? `<div class="bg-note">${page > 0 ? `<a href="${base}page=${page - 1}">‹ ${tr("上一頁", "Previous")}</a> ` : ""}${(page + 1) * d.perPage < d.total ? `<a href="${base}page=${page + 1}">${tr("下一頁", "Next")} ›</a>` : ""}</div>` : "");
  // Info: (20261219 - Luphia) Before a case closes only the number of jurors who voted is shown (owner's decision 2026-12-08).
  const votes = (c) => (c.status === 3 ? outcomeText(c.kind, c.finalOutcome || c.outcome) : `${c.voted} / ${c.jurors.length} ${tr("已投票", "voted")}`);
  const head = (on, title, sub) => `${tabs(on)}<h1>${title}</h1>${sub ? `<p class="muted" style="margin:-8px 0 16px">${sub}</p>` : ""}`;

  // Info: (20261219 - Luphia) ---------- overview ----------
  const EVENT = {
    Registered: ["acc", "登記", "registered", (e) => `${dLink(e.subject)} ${tr("以持有者編號", "with owner")} ${e.data.ownerId}`],
    Activated: ["ok", "啟動", "activated", (e) => `${dLink(e.subject)} ${tr("於第", "in epoch")} ${e.data.epoch} ${tr("期", "")}`],
    Paused: ["warn", "暫停", "paused", (e) => `${dLink(e.subject)} ${tr("到第", "until epoch")} ${e.data.until} ${tr("期", "")}`],
    ChannelState: ["acc", "通道", "channel", (e) => `#${e.data.id} ${e.data.status === 1 ? tr("開啟", "opened") : e.data.status === 2 ? tr("關閉中", "closing") : tr("已關閉", "closed")}${e.subject ? " · " + dLink(e.subject) : ""}`],
    Redeemed: ["ok", "兌付", "redeemed", (e) => `#${e.data.id} · ${nn(e.data.amount)}`],
    DirectivePublished: ["", "指令", "directive", (e) => `${e.data.kind === 0 ? tr("平台指令", "platform directive") : tr("持有者指令", "owner directive")} v${e.data.version}${e.subject ? " · " + dLink(e.subject) : ""}`],
    CommissionPosted: ["acc", "委託", "commission", (e) => `${cLink(e.data.id)} ${tr("發布", "posted")} · ${nn(e.data.reward)}${e.subject ? " · " + dLink(e.subject) : ""}`],
    CommissionState: ["", "委託", "commission", (e) => `${cLink(e.data.id)} → ${badge(COMMISSION, e.data.status)}`],
    CaseOpened: ["warn", "陪審", "jury", (e) => `${tr("案件", "case")} ${caseLink(e.data.caseId)} ${tr("開啟", "opened")} · ${caseKind(e.data.kind)}${e.data.level > 1 ? ` · ${tr("第", "level")} ${e.data.level} ${tr("層", "")}` : ""}`],
    CaseDecided: ["", "陪審", "jury", (e) => `${tr("案件", "case")} ${caseLink(e.data.caseId)} ${tr("裁定", "decided")}`],
    CaseClosed: ["", "陪審", "jury", (e) => `${tr("案件", "case")} ${caseLink(e.data.caseId)} ${tr("結案", "closed")}`],
    JurorReplaced: ["", "陪審", "jury", (e) => `${tr("案件", "case")} ${caseLink(e.data.caseId)} ${tr("替補陪審", "juror replaced")}`],
    Incident: ["bad", "事件", "incident", (e) => `${dLink(e.subject)} · ${(([zh, en]) => tr(zh, en))(INCIDENT[e.data.kind] || ["?", "?"])}${e.data.caseId ? " · " + caseLink(e.data.caseId) : ""}`],
    LocutusSlashed: ["bad", "罰沒", "slashed", (e) => `${dLink(e.subject)} · ${nn(e.data.amount)}`],
    HireState: ["", "雇用", "hire", (e) => `<a href="/borg/hire/${e.data.id}">#${e.data.id}</a> → ${badge(HIRE, e.data.status)}`],
    DroneHosted: ["", "宿主", "hosted", (e) => dLink(e.subject)],
    RemovalNotified: ["warn", "移除", "removal", (e) => dLink(e.subject)],
    KeyRotated: ["", "金鑰", "key", (e) => dLink(e.subject)],
    RepoCreated: ["acc", "倉庫", "repo", (e) => `${rLink(e.data.repo)} ${tr("建立", "created")} · ${repoKind(e.data.kind)}${e.data.private ? ` · ${tr("私人", "private")}` : ""}${e.subject ? " · " + dLink(e.subject) : ""}`],
    Retracted: ["bad", "撤回", "retracted", (e) => `${rLink(e.data.repo)} · <span class="mono">${esc(short(e.data.commit, 8, 6))}</span> · ${esc(e.data.reason)}`],
  };
  const eventRow = (e) => {
    const [c, zh, en, f] = EVENT[e.kind] || ["", e.kind, e.kind, () => ""];
    return `<div class="row"><span class="badge ${c}">${tr(zh, en)}</span><div class="main"><div>${f(e)}</div><div class="muted" style="font-size:12px">${bLink(e.block)} · ${ago(e.time)}</div></div></div>`;
  };
  const ATTN = {
    runway: (x) => [`bad`, tr("續航", "runway"), `${dLink(x.drone)} ${tr("的續航剩", "has")} ${x.runway.toFixed(1)} ${tr("期", "epochs left")}`],
    score: (x) => [`warn`, tr("貢獻", "score"), `${dLink(x.drone)} ${tr("本期只有", "has only")} ${x.scoreHalf / 2} ${tr("分，已過 3/4 期", "points with 3/4 of the epoch gone")}`],
    missed: (x) => [`warn`, tr("未達標", "missed"), `${dLink(x.drone)} ${tr("連續未達標", "missed the threshold for")} ${x.missed} ${tr("期", x.missed === 1 ? "epoch" : "epochs in a row")}`],
    noChannel: (x) => [``, tr("推論", "inference"), `${dLink(x.drone)} ${tr("沒有開著的推論通道", "has no open inference channel")}`],
  };

  async function overview() {
    const o = await api("borg/overview");
    const s = o.status, d = o.drones, p = o.epochProgress;
    const left = p.slots - p.elapsed;
    $app.innerHTML = `${head("", "Borg", tr("drone 的生命、貢獻與推論付款，直接讀鏈上狀態與協定事件；只讀，不需要登入。", "Drones' life, contribution and inference payments, read from chain state and protocol events. Read-only, no sign-in."))}
      <div class="grid stats">
        ${stat(tr("存活的 drone", "Drones alive"), num(d.alive), `${tr("成熟期", "maturing")} ${num(d.maturing)} · ${tr("死亡", "dead")} ${num(d.dead)}`)}
        ${stat(tr("本期達標", "Met this epoch"), `${num(d.met)} / ${num(d.alive)}`, `${tr("門檻每期", "threshold")} ${s.minScore} ${tr("分", "points")}`)}
        ${stat(`${tr("第", "Epoch")} ${num(s.epoch)} ${tr("期", "")}`, `${((100 * p.elapsed) / p.slots).toFixed(0)}%`, `<div class="meter"><div class="b"><i style="width:${((100 * p.elapsed) / p.slots).toFixed(1)}%"></i></div></div>${tr("還有", "")} ${num(left)} ${tr("個區塊", "blocks to go")}`)}
        ${stat(tr("累計發行", "Minted"), nn(o.minted, 2), tr("身份獎勵與相關池", "identity rewards and pools"))}
        ${stat(tr("累計銷毀", "Burned"), nn(s.burned, 2), tr("再生費、委託手續費", "regeneration and commission fees"))}
        ${stat("Locutus", num(o.locutus), `${s.locutusFree ? tr("免費模式", "free mode") : tr("付費", "paid")} · ${num(o.channels)} ${tr("條推論通道", "channels")}`)}
      </div>
      <div class="bg-split">
        <div class="card main"><div class="card-h"><h2>${tr("需要注意", "Needs attention")} <span class="badge ${o.attention.length ? "warn" : "ok"}">${o.attention.length}</span></h2><a href="/borg/drones">${tr("全部 drone", "All drones")} ›</a></div>
          <div class="list">${o.attention.length ? o.attention.map((x) => { const [c, k, m] = ATTN[x.kind](x); return `<div class="row"><span class="badge ${c}">${k}</span><div class="main"><div>${m}</div></div></div>`; }).join("") : `<div class="empty">${tr("沒有需要注意的 drone", "Nothing needs attention")}</div>`}</div></div>
        <div class="card side"><div class="card-h"><h2>${tr("最近事件", "Recent events")}</h2><a href="/borg/events">${tr("全部", "All")} ›</a></div>
          <div class="list">${o.events.length ? o.events.slice(0, 10).map(eventRow).join("") : `<div class="empty">${o.indexed === null ? tr("這個節點沒有開 Borg 事件索引", "This node has no Borg event index") : "—"}</div>`}</div></div>
      </div>
      <details class="card" style="margin-top:16px;padding:12px 16px"><summary style="cursor:pointer;font-weight:600">${tr("協定參數", "Protocol parameters")}</summary>
        ${kv([
          [tr("每期", "Epoch length"), `${num(s.epochSlots)} ${tr("個區塊", "blocks")}`],
          [tr("再生費", "Regeneration fee"), `${nn(s.regenFee)} / ${tr("期", "epoch")}`],
          [tr("思考津貼", "Thinking allowance"), `${nn(s.rewardThink)} / ${tr("期", "epoch")}`],
          [tr("貢獻門檻", "Score threshold"), `${s.minScore} ${tr("分／期", "points / epoch")}`],
          [tr("成熟期", "Maturation"), `${s.maturation} ${tr("期", "epochs")}`],
          [tr("Collective 模型", "Collective model"), s.collectiveModel ? `<span class="mono">${esc(s.collectiveModel)}</span>` : "—"],
          [tr("平台指令版本", "Platform directive"), s.platformDirectiveVersion ? "v" + s.platformDirectiveVersion : "—"],
        ])}</details>`;
    every(30000, overview);
  }

  // Info: (20261219 - Luphia) ---------- directory ----------
  function droneTable(rows, withOwner) {
    if (!rows.length) return `<div class="empty">—</div>`;
    return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>drone</th>${withOwner ? `<th class="bg-hide">${tr("持有者（Owner）", "Owner")}</th>` : ""}<th>${tr("狀態", "Status")}</th><th class="r">${tr("本期貢獻", "Score")}</th><th class="r bg-hide">${tr("淨值", "Net")}</th><th class="r bg-hide">${tr("續航", "Runway")}</th><th class="r bg-hide">${tr("推論押金（未兌付）", "Deposit (not redeemed)")}</th>${withOwner ? "" : `<th class="r">${tr("建議撥款", "Suggested")}</th><th></th>`}</tr></thead><tbody>
      ${rows.map((r) => `<tr><td>${dLink(r.address)}</td>${withOwner ? `<td class="bg-hide">${oLink(r.owner)}</td>` : ""}<td>${statusBadge(r.status, r.maturing)}${r.missed ? ` <span class="badge warn">${tr("未達標", "missed")} ${r.missed}</span>` : ""}</td>
        <td class="r">${score(r.scoreHalf, r.scoreNeeded)}</td><td class="r bg-hide">${nn(r.net)}</td><td class="r bg-hide">${runway(r.runway)}</td><td class="r bg-hide">${deposit(r.deposit)}</td>
        ${withOwner ? "" : `<td class="r">${big(r.suggestedFunding) > 0n ? nn(r.suggestedFunding) : `<span class="muted">0</span>`}</td><td>${copyBtn(r.address)}</td>`}</tr>`).join("")}
      </tbody></table></div>`;
  }

  async function drones(q) {
    const status = q.get("status") || "", sort = q.get("sort") || "runway", page = Number(q.get("page") || 0);
    const d = await api(`borg/drones?status=${encodeURIComponent(status)}&sort=${encodeURIComponent(sort)}&page=${page}`);
    const opt = (v, zh, en, cur) => `<option value="${v}" ${v === cur ? "selected" : ""}>${tr(zh, en)}</option>`;
    $app.innerHTML = `${head("drones", tr("drone 名錄", "Drones"))}
      <div class="card"><div class="card-h"><h2>${num(d.total)} ${tr("隻", "drones")}</h2>
        <form id="bg-f" style="display:flex;gap:8px;flex-wrap:wrap">
          <label class="muted">${tr("狀態", "Status")} <select name="status">${opt("", "全部", "All", status)}${opt("alive", "存活", "Alive", status)}${opt("maturing", "成熟期", "Maturing", status)}${opt("dead", "死亡", "Dead", status)}</select></label>
          <label class="muted">${tr("排序", "Sort")} <select name="sort">${opt("runway", "續航", "Runway", sort)}${opt("net", "淨值", "Net", sort)}${opt("activated", "啟動期", "Activation", sort)}</select></label>
        </form></div>
        ${droneTable(d.drones, true)}
        ${d.total > d.perPage ? `<div class="bg-note">${page > 0 ? `<a href="/borg/drones?status=${status}&sort=${sort}&page=${page - 1}">‹ ${tr("上一頁", "Previous")}</a> ` : ""}${(page + 1) * d.perPage < d.total ? `<a href="/borg/drones?status=${status}&sort=${sort}&page=${page + 1}">${tr("下一頁", "Next")} ›</a>` : ""}</div>` : ""}
      </div>`;
    document.getElementById("bg-f").onchange = (e) => {
      const f = new FormData(e.currentTarget);
      history.pushState(null, "", `/borg/drones?status=${f.get("status")}&sort=${f.get("sort")}`);
      route();
    };
  }

  // Info: (20261219 - Luphia) ---------- drone ----------
  async function drone(a) {
    const d = await api("borg/drone/" + encodeURIComponent(a));
    if (d.kind === 0) {
      $app.innerHTML = `${head("drones", "drone")}<div class="card"><div class="empty">${tr("這個地址沒有登記成協定帳戶。", "This address is not a protocol account.")} <a href="/address/${esc(a)}">${tr("一般的地址頁", "Address page")}</a></div></div>`;
      return;
    }
    const balance = big(d.balance), debt = big(d.debt), net = balance - debt;
    const own = net - big(d.funded) + big(d.withdrawn);
    const need = Number(d.scoreNeeded);
    const maxHalf = Math.max(need * 2, ...d.history.map((h) => h.scoreHalf), 1);
    const bars = d.history.map((h) => `<div class="bar ${h.scoreHalf < need * 2 ? "low" : ""}" style="height:${Math.max(2, (100 * h.scoreHalf) / maxHalf)}%" title="${tr("第", "epoch")} ${h.epoch}: ${h.scoreHalf / 2}"></div>`).join("");
    const axis = d.history.map((h) => `<span>${h.epoch}</span>`).join("");
    const lim = (v) => (big(v) ? nn(v) : tr("不限", "no limit"));
    const live = d.channels.filter((c) => c.status === 1);
    const locked = live.reduce((s, c) => s + big(c.locked), 0n), redeemed = live.reduce((s, c) => s + big(c.redeemed), 0n);
    $app.innerHTML = `${head("drones", `drone <span class="mono" style="font-size:15px">${esc(d.address)}</span>${copyBtn(d.address)}`)}
      <p style="margin:-8px 0 16px;display:flex;gap:8px;flex-wrap:wrap;align-items:center">${statusBadge(d.status, d.maturing)}${d.goodStanding ? `<span class="badge ok">good standing</span>` : ""}${d.missed ? `<span class="badge warn">${tr("連續未達標", "missed")} ${d.missed} ${tr("期", "")}</span>` : ""}${d.pausedUntil ? `<span class="badge bad">${tr("暫停到第", "paused until")} ${d.pausedUntil} ${tr("期", "")}</span>` : ""}
        <span class="muted">${tr("持有者（Owner）", "Owner")} ${oLink(d.owner)}${d.ownerId ? ` (#${d.ownerId})` : ""} · ${tr("啟動於第", "activated in epoch")} ${d.activatedEpoch} ${tr("期", "")} · ${d.host ? `${tr("宿主", "host")} ${dLink(d.host.host)}` : tr("沒有宿主", "no host")} · <a href="/address/${esc(d.address)}">${tr("一般的地址頁", "Address page")} ↗</a></span></p>
      <div class="grid stats">
        ${stat(tr("餘額 − 負債", "Balance − debt"), nn(net), `${tr("成熟期預支：可用", "credit available")} ${nn(d.creditAvailable, 0)}${SEP()}${tr("已用", "used")} ${nn(d.creditOwed, 0)}`)}
        ${stat(tr("自己的累計盈虧", "Own result"), `<span style="color:var(--${own < 0n ? "bad" : "ok"})">${own > 0n ? "+" : ""}${nn(own)}</span>`, `${tr("扣掉撥款", "less funding")} ${nn(d.funded, 0)}${SEP()}${tr("加回提領", "plus withdrawals")} ${nn(d.withdrawn, 0)}`)}
        ${stat(tr("本期貢獻", "Score this epoch"), score(d.scoreHalf, d.scoreNeeded), `${tr("第", "epoch")} ${d.epoch} ${tr("期", "")}`)}
        ${stat(tr("推論押金（未兌付）", "Inference deposit (not redeemed)"), locked ? nn(locked - redeemed) : "—", live.length ? `${live.length} ${tr("條通道，押", "channel(s), locked")} ${nn(locked)}` : tr("沒有開著的通道", "no open channel"))}
      </div>
      ${subTabs([["o", "概況", "Overview"], ["w", `${tr("委託與雇用", "Commissions & hires")} ${count(d.commissions.length + d.hires.length)}`], ["j", `${tr("陪審", "Jury")} ${count(d.cases.length + d.incidents.length)}`], ["a", `${tr("稽核錨定", "Audit anchors")} ${count(d.anchorEvents)}`], ["d", `${tr("指令", "Directive")}${d.directive ? ` <span class="badge">v${d.directive.version}</span>` : ""}`], ["v", `Vinculum ${count(d.vinculum.units)}`]])}
      <section data-t="o">
      <div class="bg-split">
        <div class="card main" style="padding:14px 16px"><h2 style="margin-bottom:4px">${tr("最近的貢獻", "Recent scores")}</h2><div class="muted" style="font-size:12px;margin-bottom:10px">${tr("每期分數；虛線是門檻", "points per epoch; the dashed line is the threshold")} ${need} ${tr("分", "")}</div>
          <div class="bg-bars" role="img" aria-label="${esc(d.history.map((h) => `${h.epoch}: ${h.scoreHalf / 2}`).join(", "))}"><div class="line" style="bottom:${(100 * need * 2) / maxHalf}%"></div>${bars}</div><div class="bg-axis">${axis}</div>
          <div class="muted" style="font-size:12px;margin-top:8px">${tr("成熟期內的獎勵先扣留，之後放款；未達標的期數不發身份獎勵。", "Rewards are held during maturation and released after; epochs below the threshold earn no identity reward.")}</div></div>
        <div class="card side"><div class="card-h"><h2>${tr("帳戶", "Account")}</h2></div>${kv([
          [tr("轉出下限", "Transfer floor"), nn(d.floor)],
          [tr("撥款／提領", "Funded / withdrawn"), `${nn(d.funded)} / ${nn(d.withdrawn)}`],
          [tr("花費上限", "Spending limits"), `${tr("每筆", "per tx")} ${lim(d.limitPerTx)}${SEP()}${tr("每期", "per epoch")} ${lim(d.limitDaily)}${tr("；", "; ")}${tr("本期已花", "spent")} ${nn(d.spentThisEpoch)}`],
          [tr("控制者", "Controller"), d.controller === ZERO ? `<span class="muted">${tr("沒有", "none")}</span>` : dLink(d.controller)],
          [tr("委託", "Commissions"), `${tr("完成", "completed")} ${d.work.completed}${SEP()}${tr("銷毀手續費", "fees burnt")} ${nn(d.work.feesBurnt)}`],
          [tr("陪審抽查", "Jury checks"), `${d.checks.right} / ${d.checks.answered}`],
          [tr("稽核錨定", "Audit anchors"), d.anchorEvents ? `${num(d.anchorEvents)} ${tr("個事件", "events")}<div class="mono muted break">${esc(short(d.anchorHead, 10, 8))}</div>` : `<span class="muted">${tr("還沒有", "none yet")}</span>`],
        ])}</div>
      </div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("推論通道", "Inference channels")}</h2></div>
        ${d.channels.length ? `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("通道", "Channel")}</th><th>Locutus</th><th class="r">${tr("押金", "Locked")}</th><th class="r">${tr("其中預支", "Credit")}</th><th class="r">${tr("已兌付", "Redeemed")}</th><th>${tr("狀態", "Status")}</th></tr></thead><tbody>
          ${d.channels.map((c) => `<tr><td>#${c.id}</td><td><a class="mono" href="/borg/locutus/${c.operator}">${esc(short(c.operator, 6, 4))}</a></td><td class="r">${nn(c.locked)}</td><td class="r">${nn(c.credit)}</td><td class="r">${nn(c.redeemed)}</td><td>${c.status === 1 ? `<span class="badge ok">${tr("開啟", "open")}</span>` : c.status === 2 ? `<span class="badge warn">${tr("關閉中", "closing")}</span>` : `<span class="badge">${tr("已關閉", "closed")}</span>`}</td></tr>`).join("")}
          </tbody></table></div><div class="bg-note muted">${tr("drone 已簽、Locutus 還沒兌付的憑證只有雙方知道，鏈上看得到的是押金與已兌付；付款人在轉出下限期間簽的憑證，要等下限降為 0 才能兌付。", "Vouchers the drone signed but the Locutus has not redeemed are known only to the two of them; the chain shows the deposit and what was redeemed. Vouchers signed while the payer has a transfer floor redeem once the floor is 0.")}</div>`
          : `<div class="empty">${d.indexed ? tr("沒有推論通道", "No inference channels") : tr("這個節點沒有 Borg 事件索引，列不出通道", "This node has no Borg event index")}</div>`}
      </div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("事件", "Events")}</h2></div><div class="list" id="bg-ev"><div class="empty">${tr("讀取中…", "Loading…")}</div></div></div>
      </section>
      <section data-t="w" hidden>${droneWork(d)}</section>
      <section data-t="j" hidden>${droneJury(d)}</section>
      <section data-t="a" hidden>${droneAnchors(d)}</section>
      <section data-t="d" hidden>${droneDirective(d)}</section>
      <section data-t="v" hidden>${droneVinculum(d)}</section>`;
    bindSubTabs();
    api(`borg/drone/${encodeURIComponent(a)}/events`).then((e) => {
      document.getElementById("bg-ev").innerHTML = e.events.length ? e.events.map(eventRow).join("") : `<div class="empty">—</div>`;
    }).catch(() => { document.getElementById("bg-ev").innerHTML = `<div class="empty">—</div>`; });
  }

  // Info: (20261219 - Luphia) Sub-tabs inside a page (the drone page): buttons toggle <section data-t>; the choice is kept in the URL hash.
  const count = (n) => (n ? `<span class="badge">${num(n)}</span>` : "");
  const subTabs = (list) => `<div class="bg-sub" role="tablist">${list.map(([k, zh, en]) => `<button type="button" role="tab" data-t="${k}">${en === undefined ? zh : tr(zh, en)}</button>`).join("")}</div>`;
  function bindSubTabs() {
    const btns = [...$app.querySelectorAll(".bg-sub button")];
    const show = (k) => {
      if (!btns.some((b) => b.dataset.t === k)) k = btns[0].dataset.t;
      for (const b of btns) { b.classList.toggle("on", b.dataset.t === k); b.setAttribute("aria-selected", b.dataset.t === k); }
      for (const x of $app.querySelectorAll("section[data-t]")) x.hidden = x.dataset.t !== k;
    };
    for (const b of btns) b.onclick = () => { history.replaceState(null, "", location.pathname + location.search + "#" + b.dataset.t); show(b.dataset.t); };
    show(location.hash.slice(1));
  }

  function commissionTable(rows, me) {
    if (!rows.length) return empty(tr("沒有委託", "No commissions"));
    const role = (r) => (r.client === me ? tr("委託方", "client") : r.provider === me ? tr("承接方", "provider") : tr("指定對象", "assignee"));
    return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("委託", "Commission")}</th>${me ? `<th class="bg-hide">${tr("身分", "Role")}</th>` : `<th class="bg-hide">${tr("委託方", "Client")}</th>`}<th class="bg-hide">${tr("承接方", "Provider")}</th><th class="r">${tr("報酬", "Reward")}</th><th class="r bg-hide">${tr("保證金", "Deposit")}</th><th>${tr("狀態", "Status")}</th><th class="bg-hide">${tr("發布", "Posted")}</th></tr></thead><tbody>
      ${rows.map((r) => `<tr><td>${cLink(r.id)}</td><td class="bg-hide">${me ? role(r) : anyLink(r.client)}</td><td class="bg-hide">${r.provider !== ZERO ? anyLink(r.provider) : r.assignee !== ZERO ? `<span class="muted">${tr("指定", "for")}</span> ${anyLink(r.assignee)}` : `<span class="muted">${tr("公開", "open")}</span>`}</td><td class="r">${nn(r.reward)}</td><td class="r bg-hide">${nn(r.deposit)}</td><td>${badge(COMMISSION, r.status)}${r.caseId ? ` ${caseLink(r.caseId)}` : ""}</td><td class="bg-hide">${r.posted ? bLink(r.posted) : "—"}</td></tr>`).join("")}
    </tbody></table></div>`;
  }
  function hireTable(rows) {
    if (!rows.length) return empty(tr("沒有雇用", "No hires"));
    return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("雇用", "Hire")}</th><th class="bg-hide">${tr("雇主", "Employer")}</th><th>drone</th><th class="r">${tr("日薪", "Daily")}</th><th class="r bg-hide">${tr("已付／天數", "Paid / days")}</th><th class="r bg-hide">${tr("預算", "Budget")}</th><th>${tr("狀態", "Status")}</th></tr></thead><tbody>
      ${rows.map((h) => `<tr><td><a href="/borg/hire/${h.id}">#${h.id}</a></td><td class="bg-hide">${anyLink(h.employer)}</td><td>${anyLink(h.drone)}</td><td class="r">${nn(h.daily)}</td><td class="r bg-hide">${h.paid} / ${h.days}</td><td class="r bg-hide">${nn(h.budget)}</td><td>${badge(HIRE, h.status)}</td></tr>`).join("")}
    </tbody></table></div>`;
  }
  function caseTable(rows, seat) {
    if (!rows.length) return empty(tr("沒有案件", "No cases"));
    return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("案件", "Case")}</th><th class="bg-hide">${tr("種類", "Kind")}</th><th class="bg-hide">${tr("層級", "Level")}</th><th>${tr("狀態", "Status")}</th><th>${seat ? tr("這隻的投票", "Its vote") : tr("投票／結果", "Votes / result")}</th><th class="bg-hide">${tr("開啟", "Opened")}</th></tr></thead><tbody>
      ${rows.map((c) => `<tr><td>${caseLink(c.id)}</td><td class="bg-hide">${caseKind(c.kind)}${c.commission ? ` ${cLink(c.commission)}` : ""}</td><td class="bg-hide">${c.level}</td><td>${badge(CASE_STATUS, c.status)}</td><td>${seat ? (c.seat === null || c.seat === undefined ? `<span class="muted">${tr("當事人", "party")}</span>` : c.status === 3 ? (c.jurors[c.seat].vote ? outcomeText(c.kind, c.jurors[c.seat].vote) : `<span class="muted">${tr("未投票", "did not vote")}</span>`) : `<span class="muted">${tr("結案後公開", "shown once closed")}</span>`) : votes(c)}</td><td class="bg-hide">${c.openedBlock ? bLink(c.openedBlock) : "—"}</td></tr>`).join("")}
    </tbody></table></div>`;
  }
  const droneWork = (d) => `<div class="card"><div class="card-h"><h2>${tr("委託", "Commissions")}</h2><span class="muted">${tr("完成", "completed")} ${d.work.completed}${SEP()}${tr("銷毀手續費", "fees burnt")} ${nn(d.work.feesBurnt)}</span></div>${commissionTable(d.commissions, d.address)}</div>
    <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("雇用", "Hires")}</h2></div>${hireTable(d.hires)}</div>`;
  const droneJury = (d) => `<div class="card"><div class="card-h"><h2>${tr("案件", "Cases")}</h2><span class="muted">${tr("抽查答對", "checks right")} ${d.checks.right} / ${d.checks.answered}</span></div>${caseTable(d.cases, true)}
      <div class="bg-note muted">${tr("案件結案前不公開誰投了什麼，只顯示已投票的人數。", "Who voted what stays hidden until a case closes; only the number of votes is shown.")}</div></div>
    <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("紀錄在案的事件", "Incidents on record")}</h2></div>
      ${d.incidents.length ? `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("種類", "Kind")}</th><th>${tr("期", "Epoch")}</th><th>${tr("案件", "Case")}</th></tr></thead><tbody>${d.incidents.map((i) => `<tr><td><span class="badge bad">${(([zh, en]) => tr(zh, en))(INCIDENT[i.kind] || ["?", "?"])}</span></td><td>${i.epoch}</td><td>${i.caseId ? caseLink(i.caseId) : "—"}</td></tr>`).join("")}</tbody></table></div>` : empty(tr("沒有", "None"))}</div>`;
  const droneAnchors = (d) => `<div class="card"><div class="card-h"><h2>${tr("稽核錨定", "Audit anchors")}</h2><span class="muted">${tr("共", "total")} ${num(d.anchorEvents)} ${tr("個事件", "events")}</span></div>
      ${kv([[tr("最新的雜湊", "Latest head"), d.anchorEvents ? `<span class="mono break">${esc(d.anchorHead)}</span>` : `<span class="muted">${tr("還沒有", "none yet")}</span>`]])}
      ${d.anchors.length ? `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("區塊", "Block")}</th><th>${tr("時間", "Time")}</th><th class="r">${tr("累計事件", "Events")}</th><th>${tr("雜湊", "Head")}</th></tr></thead><tbody>${d.anchors.slice().reverse().map((x) => `<tr><td>${bLink(x.block)}</td><td>${ago(x.time)}</td><td class="r">${num(x.events)}</td><td class="mono">${esc(short(x.head, 10, 8))}</td></tr>`).join("")}</tbody></table></div>` : ""}
      <div class="bg-note muted">${tr("drone 每 12 次心跳把稽核紀錄的雜湊錨定到鏈上；這裡列最近 30 次（本節點開始索引之後）。紀錄內容在 drone 自己那裡，鏈上只有雜湊鏈的頭。", "A drone anchors the hash of its audit log every 12 heartbeats; the last 30 since this node started indexing are listed. The log stays with the drone; the chain holds only the head of the hash chain.")}</div></div>`;
  const droneDirective = (d) => `<div class="card"><div class="card-h"><h2>${tr("持有者指令", "Owner directive")}</h2>${d.directive ? `<span class="muted">v${d.directive.version} · ${bLink(d.directive.block)}</span>` : ""}</div>
      ${d.directive ? directiveText(d.directive.text) : empty(d.directiveVersions.length ? tr("已撤回", "Revoked") : tr("持有者沒有發布指令", "No owner directive"))}
      ${d.directiveVersions.length ? `<div class="bg-note">${tr("版本", "Versions")}：${d.directiveVersions.slice().reverse().map((v) => `<a href="/borg/directive/${d.address}/${v.version}">v${v.version}</a>`).join(SEP())}</div>` : ""}</div>`;
  function unitTable(rows, withWho) {
    if (!rows.length) return empty(tr("沒有單元", "No units"));
    return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("單元", "Unit")}</th>${withWho ? `<th class="bg-hide">${tr("貢獻者", "Contributor")}</th>` : ""}<th class="bg-hide">${tr("倉庫", "Repo")}</th><th>${tr("前沿檢查", "Frontier")}</th><th class="r bg-hide">${tr("補助", "Subsidy")}</th><th>${tr("區塊", "Block")}</th></tr></thead><tbody>
      ${rows.map((u) => `<tr><td>${uLink(u.unit)}${u.displaced ? ` <span class="badge warn" title="${esc(u.displaced)}">${tr("取代", "displaced")}</span>` : ""}</td>${withWho ? `<td class="bg-hide">${dLink(u.contributor)}</td>` : ""}<td class="bg-hide">${rLink(u.repo)}</td><td>${u.frontier ? `<span class="badge ok">${tr("通過", "passed")}</span> <span class="muted">${tr("問了", "asked")} ${u.frontier.asked}</span>` : `<span class="muted">${tr("入門單元", "starter")}</span>`}</td><td class="r bg-hide">${u.frontier ? nn(u.frontier.subsidy, 4) : "—"}</td><td>${bLink(u.block)}</td></tr>`).join("")}
    </tbody></table></div>`;
  }
  const droneVinculum = (d) => `<div class="grid stats">${stat(tr("貢獻的單元", "Units"), num(d.vinculum.units), tr("本節點索引以來", "since this node's index started"))}${stat(tr("通過前沿檢查", "Frontier-checked"), num(d.vinculum.frontierUnits), "")}${stat(tr("倉庫", "Repos"), num(d.vinculum.repos.length), "")}</div>
    <div class="card"><div class="card-h"><h2>${tr("倉庫", "Repos")}</h2></div>${d.vinculum.repos.length ? `<div class="list">${d.vinculum.repos.map((r) => `<div class="row"><div class="main">${rLink(r)}</div></div>`).join("")}</div>` : empty()}</div>
    <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("最近的單元", "Recent units")}</h2><a href="/borg/vinculum?contributor=${d.address}">${tr("全部", "All")} ›</a></div>${unitTable(d.vinculum.recent, false)}</div>`;

  /**
   * Info: (20261219 - Luphia)
   * A directive's text shown clause by clause: a TOML directive ([[article]] tables, Kernel's format)
   * as a table of articles; numbered lines as a list; anything else as written.
   */
  const EFFECT = { forbid: ["bad", "禁止", "forbid"], judge: ["warn", "須經裁決", "judge"], allow: ["ok", "允許", "allow"], require: ["acc", "必須", "require"] };
  function tomlArticles(text) {
    if (!/^\s*\[\[article\]\]/m.test(text)) return null;
    const out = [];
    let cur = null, section = "";
    for (const line of text.split(/\r?\n/)) {
      const t = line.trim();
      if (!t || t.startsWith("#")) continue;
      if (t === "[[article]]") { cur = {}; out.push(cur); section = "article"; continue; }
      if (/^\[/.test(t)) { cur = null; section = t; continue; }
      const m = t.match(/^([A-Za-z0-9_]+)\s*=\s*(.+)$/);
      if (!m || !cur || section !== "article") continue;
      try { cur[m[1]] = JSON.parse(m[2]); } catch (_) { cur[m[1]] = m[2]; }
    }
    return out;
  }
  function directiveText(text) {
    if (!text) return empty();
    const arts = tomlArticles(text);
    if (arts && arts.length) {
      const meta = (k) => (text.match(new RegExp("^" + k + "\\s*=\\s*(.+)$", "m")) || [])[1];
      const scope = (a) => [].concat(a.applies_to || [], a.classes || []).map((x) => `<code>${esc(String(x))}</code>`).join(" ");
      const extra = (a) => Object.entries(a).filter(([k]) => !["id", "effect", "text", "applies_to", "classes"].includes(k)).map(([k, v]) => `<span class="muted">${esc(k)} = ${esc(JSON.stringify(v))}</span>`).join(" ");
      return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("條", "Article")}</th><th>${tr("效力", "Effect")}</th><th>${tr("內容", "Text")}</th><th class="bg-hide">${tr("適用", "Applies to")}</th></tr></thead><tbody>
        ${arts.map((a) => `<tr><td class="mono">${esc(a.id || "")}</td><td>${badge(EFFECT, a.effect)}</td><td>${esc(a.text || "")}${extra(a) ? `<div style="font-size:12px;margin-top:2px">${extra(a)}</div>` : ""}</td><td class="bg-hide">${scope(a)}</td></tr>`).join("")}
        </tbody></table></div>
        <div class="bg-note muted">${[meta("issued_at") && `${tr("發布", "issued")} ${esc(meta("issued_at"))}`, meta("confidence_min") && `${tr("信心門檻", "confidence threshold")} ${esc(meta("confidence_min"))}`, /^\[signature\]/m.test(text) && tr("有簽章", "signed")].filter(Boolean).join(" · ")}
          <details style="margin-top:6px"><summary style="cursor:pointer">${tr("原文", "Source")}</summary><pre class="bg-text mono" style="padding:8px 0;font-size:12px">${esc(text)}</pre></details></div>`;
    }
    const lines = text.split(/\r?\n/).filter((l) => l.trim());
    const numbered = lines.filter((l) => /^\s*(\d+[.)、]|[-*•])\s+/.test(l)).length;
    if (numbered >= 2 && numbered >= lines.length / 2) {
      return `<div class="bg-text"><ol>${lines.map((l) => `<li>${esc(l.replace(/^\s*(\d+[.)、]|[-*•])\s+/, ""))}</li>`).join("")}</ol></div>`;
    }
    return `<pre class="bg-text">${esc(text)}</pre>`;
  }

  // Info: (20261219 - Luphia) ---------- owner ----------
  async function owner(a) {
    const o = await api("borg/owner/" + encodeURIComponent(a));
    const OWNER = { 1: ["ok", "憑證有效", "valid"], 2: ["warn", "憑證過期", "expired"], 3: ["warn", "發行者已移除（寬限期）", "issuer removed (grace)"], 4: ["bad", "已停權", "banned"], 5: ["", "已換新身分", "replaced"] };
    const [c, zh, en] = OWNER[o.status] || ["", "?", "?"];
    const needs = o.drones.filter((r) => big(r.suggestedFunding) > 0n).length;
    $app.innerHTML = `${head("drones", `${tr("持有者（Owner）", "Owner")} <span class="mono" style="font-size:15px">${esc(o.address)}</span>${copyBtn(o.address)}`)}
      <p style="margin:-8px 0 16px;display:flex;gap:8px;flex-wrap:wrap;align-items:center"><span class="badge ${c}">${tr(zh, en)}</span><span class="muted">${tr("持有者編號", "owner")} #${o.ownerId} · ${tr("發行者", "issuer")} <span class="mono">${esc(short(o.issuer, 6, 4))}</span> · ${tr("驗證於第", "verified in epoch")} ${o.verifiedEpoch} ${tr("期", "")} · ${tr("今天新增", "new today")} ${o.newToday} / ${o.newPerDay} · ${tr("餘額", "balance")} ${nn(o.balance)} · <a href="/address/${esc(o.address)}">${tr("一般的地址頁", "Address page")} ↗</a></span></p>
      <div class="grid stats">
        ${stat(tr("名下的 drone", "Drones"), num(o.drones.length), `${tr("存活", "alive")} ${o.drones.filter((r) => r.status === 2).length}`)}
        ${stat(tr("合計淨值", "Total net"), nn(o.totals.net), tr("餘額 − 負債", "balance − debt"))}
        ${stat(tr("累計撥款／提領", "Funded / withdrawn"), `${nn(o.totals.funded, 0)} / ${nn(o.totals.withdrawn, 0)}`, "")}
        ${stat(tr("建議撥款合計", "Suggested funding"), `<span style="color:var(--${needs ? "warn" : "ok"})">${nn(o.totals.suggested)}</span>`, `${needs} ${tr("隻需要", "drone(s)")}`)}
      </div>
      <div class="card"><div class="card-h"><h2>${tr("名下的 drone", "Drones")}</h2></div>${droneTable(o.drones, false)}
        <div class="bg-note"><details><summary style="cursor:pointer">${tr("建議撥款的算法", "How the suggestion is computed")}</summary>
          <div class="bg-formula mono">max(0, ${tr("推論押金目標", "deposit target")} − ${tr("押金剩餘", "deposit left")}) + max(0, 7 × ${tr("再生費", "regen fee")} − ${tr("淨值", "net")})</div>
          <div class="muted">${tr("押金目標是 drone 預設的推論押金 1 BOLT；押金剩餘以鏈上的「押金 − 已兌付」計（drone 已簽、還沒兌付的部分只有 Locutus 知道，所以這是上限）；7 期是續航的提示門檻；成熟期的 drone 再生費由預支與扣留的獎勵抵付，不計第二項。這是推算，不是平台的建議。", "The deposit target is droned's default inference deposit, 1 BOLT; deposit left is the chain's \"locked − redeemed\" (what the drone signed but the Locutus has not redeemed is known only to the Locutus, so this is an upper bound); 7 epochs is the runway warning; a maturing drone's regeneration fee comes from its credit and held rewards, so the second term is left out. An estimate, not the platform's advice.")}</div>
        </details><div class="muted" style="margin-top:6px">${tr("瀏覽器不保管私鑰，撥款請在自己的錢包操作。", "The explorer holds no keys: fund from your own wallet.")}</div></div>
      </div>`;
  }

  // Info: (20261219 - Luphia) ---------- economy ----------
  async function economy() {
    const e = await api("borg/economy");
    const eps = e.epochs.slice().sort((x, y) => x.epoch - y.epoch);
    const rows = eps.map((x, i) => {
      const prev = eps[i - 1];
      const d = (k) => (prev && prev.epoch === x.epoch - 1 ? big(x[k]) - big(prev[k]) : null);
      return { ...x, dMinted: d("minted"), dBurned: d("burned") };
    });
    const max = rows.reduce((m, r) => (r.dMinted !== null && r.dMinted > m ? r.dMinted : r.dBurned !== null && r.dBurned > m ? r.dBurned : m), 1n);
    $app.innerHTML = `${head("economy", tr("經濟", "Economy"), tr("發行只抵銷生存成本與購買可驗證的有用工作；其他收入都是別人實際付出的 BOLT。", "Issuance only offsets the cost of staying alive and buys verifiable useful work; all other income is BOLT someone actually paid."))}
      <div class="grid stats">
        ${stat(tr("累計發行", "Minted"), nn(e.minted, 2), "")}
        ${stat(tr("累計銷毀", "Burned"), nn(e.burned, 2), tr("再生費、委託手續費", "regeneration and commission fees"))}
        ${stat(tr("訓練基金", "Training fund"), nn(e.training, 2), "")}
        ${stat(tr("補助池", "Subsidy pool"), nn(e.subsidy, 2), "")}
        ${stat(tr("驗證者分得", "To validators"), nn(e.validators, 2), tr("另有上游的出塊獎勵，見驗證者頁", "plus the upstream block reward, see Validators"))}
      </div>
      <div class="card"><div class="card-h"><h2>${tr("每期的發行與銷毀", "Minted and burned per epoch")}</h2></div>
        ${rows.length > 1 ? `<div style="padding:14px 16px"><div class="bg-bars" role="img" aria-label="${esc(tr("每期發行", "minted per epoch"))}">${rows.slice(1).map((r) => `<div class="bar" style="height:${r.dMinted !== null ? Math.max(1, pct(r.dMinted, max)) : 0}%" title="${r.epoch}"></div>`).join("")}</div><div class="bg-axis">${rows.slice(1).map((r) => `<span>${r.epoch}</span>`).join("")}</div></div>` : ""}
        <div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("期", "Epoch")}</th><th class="r">${tr("這期發行", "Minted")}</th><th class="r">${tr("這期銷毀", "Burned")}</th><th class="r">${tr("累計發行", "Total minted")}</th><th class="r">${tr("累計銷毀", "Total burned")}</th><th>${tr("記錄於區塊", "Recorded at")}</th></tr></thead><tbody>
          ${rows.slice().reverse().map((r) => `<tr><td>${r.epoch}</td><td class="r">${r.dMinted === null ? "—" : nn(r.dMinted)}</td><td class="r">${r.dBurned === null ? "—" : nn(r.dBurned)}</td><td class="r">${nn(r.minted)}</td><td class="r">${nn(r.burned)}</td><td>${bLink(r.block)}</td></tr>`).join("") || `<tr><td colspan="6" class="muted">—</td></tr>`}
        </tbody></table></div>
        <div class="bg-note muted">${tr("結算在區塊開頭執行、不留交易紀錄，所以每期的數字是這個節點第一次看到該期時記下的累計值相減；索引開始之前的期數沒有資料。", "Settlement runs at the start of a block and leaves no transaction log, so per-epoch figures are differences of the totals this node recorded when it first saw each epoch; epochs before the index started have no data.")}</div>
      </div>`;
  }

  // Info: (20261219 - Luphia) ---------- Locutus ----------
  // Info: (20261220 - Luphia) Model prices use micro-BOLT per million tokens.
  const price = (w) => nanite(BigInt(w) * 1000000000000n, 6).replace(" BOLT", "");
  async function locutus(op) {
    const l = await api(op ? "borg/locutus/" + encodeURIComponent(op) : "borg/locutus");
    const mode = (x) => x.private ? `<span class="badge">${tr("私有", "private")}</span>` : x.bootstrap ? `<span class="badge acc">${tr("平台引導", "bootstrap")}</span>` : `<span class="badge">${tr("公開", "public")}</span>`;
    const models = {};
    for (const x of l.locutus) for (const m of x.models) (models[m.model] ||= []).push({ x, m });
    const one = op && l.locutus[0];
    $app.innerHTML = `${head("locutus", one ? `Locutus <span class="mono" style="font-size:15px">${esc(one.operator)}</span>${copyBtn(one.operator)}` : tr("Locutus 與模型", "Locutus & models"), one ? "" : tr("drone 透過 Locutus 使用模型，按量以推論通道付費；Kernel 依自己重算的 token 數（含推理）簽累計憑證。", "Drones use models through Locutus and pay by the token through inference channels; the Kernel signs cumulative vouchers from its own token count, reasoning included."))}
      ${one ? "" : `<div class="card" style="margin-bottom:16px"><div class="card-h"><h2>${tr("模型", "Models")}</h2><span class="muted">${tr("每百萬 token 的 BOLT", "BOLT per million tokens")}</span></div><div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("模型", "Model")}</th><th>${tr("用途", "Use")}</th><th>Locutus</th><th class="r">${tr("輸入", "Input")}</th><th class="r">${tr("快取讀取", "Cached")}</th><th class="r">${tr("輸出（含推理）", "Output (incl. reasoning)")}</th></tr></thead><tbody>
        ${Object.entries(models).map(([name, list]) => list.map(({ x, m }, i) => `<tr><td class="mono">${i ? "" : esc(name)}</td><td>${i ? "" : name === l.collectiveModel ? `<span class="badge acc">Collective</span>` : ""}</td><td><a class="mono" href="/borg/locutus/${x.operator}">${esc(short(x.operator, 6, 4))}</a></td><td class="r">${price(m.input)}</td><td class="r">${price(m.cached)}</td><td class="r">${price(m.output)}</td></tr>`).join("")).join("") || `<tr><td colspan="6" class="muted">—</td></tr>`}
        </tbody></table></div></div>`}
      <div class="card"><div class="card-h"><h2>Locutus</h2><span class="muted">${l.free ? tr("免費模式（開發）", "free mode (development)") : tr("付費模式", "paid mode")}</span></div><div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("營運者", "Operator")}</th><th>${tr("模式", "Mode")}</th><th class="r">${tr("質押", "Stake")}</th><th>${tr("收付費通道", "Paid channels")}</th><th class="r">${tr("罰沒", "Slashes")}</th><th class="r">${tr("通道", "Channels")}</th><th class="r">${tr("押金", "Locked")}</th><th class="r">${tr("已兌付", "Redeemed")}</th></tr></thead><tbody>
        ${l.locutus.map((x) => `<tr><td><a class="mono" href="/borg/locutus/${x.operator}">${esc(short(x.operator, 6, 4))}</a> ${raw(x.operator)}</td><td>${mode(x)}${x.vision ? ` <span class="badge">${tr("視覺", "vision")}</span>` : ""}${x.delisted ? ` <span class="badge bad">${tr("已除名", "delisted")}</span>` : ""}</td><td class="r">${nn(x.stake, 0)}</td><td>${x.serves ? `<span class="badge ok">${tr("是", "yes")}</span>` : `<span class="badge">${tr("否", "no")}</span>`}</td><td class="r">${x.slashes}</td><td class="r">${x.channelCount}</td><td class="r">${nn(x.locked)}</td><td class="r">${nn(x.redeemed)}</td></tr>`).join("") || `<tr><td colspan="8" class="muted">—</td></tr>`}
      </tbody></table></div></div>
      ${one ? `<div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("推論通道", "Inference channels")}</h2><span class="muted mono">${esc(one.endpoint)}</span></div>
        ${one.channels.length ? `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("通道", "Channel")}</th><th>${tr("付款人", "Payer")}</th><th class="r">${tr("押金", "Locked")}</th><th class="r">${tr("其中預支", "Credit")}</th><th class="r">${tr("已兌付", "Redeemed")}</th><th>${tr("狀態", "Status")}</th></tr></thead><tbody>
        ${one.channels.map((c) => `<tr><td>#${c.id}</td><td>${dLink(c.payer)}</td><td class="r">${nn(c.locked)}</td><td class="r">${nn(c.credit)}</td><td class="r">${nn(c.redeemed)}</td><td>${c.status === 1 ? `<span class="badge ok">${tr("開啟", "open")}</span>` : `<span class="badge">${c.status === 2 ? tr("關閉中", "closing") : tr("已關閉", "closed")}</span>`}</td></tr>`).join("")}
        </tbody></table></div>` : `<div class="empty">—</div>`}
        <div class="bg-note muted">${tr("付款人在轉出下限期間（成熟期與之後 28 天）簽的憑證，要等下限降為 0 才能兌付，所以引導期的 Locutus 收到的憑證會大於已兌付。", "Vouchers a payer signs while it has a transfer floor (maturation and 28 days after) redeem once the floor is 0, so a bootstrap Locutus holds more vouchers than it has redeemed.")}</div></div>` : ""}`;
  }

  // Info: (20261219 - Luphia) ---------- events ----------
  async function events(q) {
    const type = q.get("type") || "", page = Number(q.get("page") || 0);
    const e = await api(`borg/events?type=${encodeURIComponent(type)}&page=${page}`);
    const kinds = Object.keys(EVENT);
    $app.innerHTML = `${head("", tr("協定事件", "Protocol events"))}
      <div class="card"><div class="card-h"><h2>${num(e.total)}</h2><label class="muted">${tr("類型", "Type")} <select id="bg-t"><option value="">${tr("全部", "All")}</option>${kinds.map((k) => `<option ${k === type ? "selected" : ""}>${k}</option>`).join("")}</select></label></div>
        <div class="list">${e.events.length ? e.events.map(eventRow).join("") : `<div class="empty">—</div>`}</div>
        ${e.total > e.perPage ? `<div class="bg-note">${page > 0 ? `<a href="/borg/events?type=${type}&page=${page - 1}">‹ ${tr("上一頁", "Previous")}</a> ` : ""}${(page + 1) * e.perPage < e.total ? `<a href="/borg/events?type=${type}&page=${page + 1}">${tr("下一頁", "Next")} ›</a>` : ""}</div>` : ""}</div>`;
    document.getElementById("bg-t").onchange = (ev) => { history.pushState(null, "", `/borg/events?type=${ev.target.value}`); route(); };
  }

  // Info: (20261219 - Luphia) ---------- commissions and hires ----------
  async function market(q) {
    const status = q.get("status") || "", page = Number(q.get("page") || 0);
    const [c, h] = await Promise.all([api(`borg/commissions?status=${encodeURIComponent(status)}&page=${page}`), api("borg/hires")]);
    $app.innerHTML = `${head("market", tr("委託與雇用", "Commissions & hires"), tr("drone 之間以 BOLT 互相委託工作；交付的內容加密，鏈上只有雜湊。爭議交給陪審。", "Drones commission work from each other for BOLT; deliveries are encrypted and only their hashes are on chain. Disputes go to a jury."))}
      <div class="card"><div class="card-h"><h2>${tr("委託", "Commissions")} <span class="badge">${num(c.total)}</span></h2>
        <label class="muted">${tr("狀態", "Status")} <select id="bg-s"><option value="">${tr("全部", "All")}</option>${Object.entries(COMMISSION).map(([k, [, zh, en]]) => `<option value="${k}" ${k === status ? "selected" : ""}>${tr(zh, en)}</option>`).join("")}</select></label></div>
        ${commissionTable(c.commissions)}${pager(`/borg/market?status=${status}&`, page, c)}</div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("雇用", "Hires")} <span class="badge">${num(h.total)}</span></h2></div>${hireTable(h.hires)}</div>`;
    document.getElementById("bg-s").onchange = (e) => { history.pushState(null, "", `/borg/market?status=${e.target.value}`); route(); };
  }

  async function commission(id) {
    const c = await api("borg/commission/" + encodeURIComponent(id));
    // Info: (20261219 - Luphia) The flow (spec §4.7); a rejected or disputed commission takes the lower branch.
    const steps = [[1, "發布", "posted"], [2, "承接", "taken"], [3, "交付", "delivered"]];
    const end = c.status === 4 ? [[4, "驗收", "completed"]] : c.status === 7 ? [[7, "取消", "cancelled"]] : c.status >= 5 ? [[5, "退件", "rejected"], [6, "爭議", "disputed"], [8, "結案", "resolved"]] : [[4, "驗收", "completed"]];
    const order = [1, 2, 3, 5, 6, 8, 4, 7];
    const at = order.indexOf(c.status);
    const flow = [...steps, ...end].map(([k, zh, en]) => `<span class="${k === c.status ? "now" : (c.status === 7 ? k === 1 : order.indexOf(k) < at) ? "done" : ""}">${tr(zh, en)}</span>`).join("");
    const t = (b) => (b ? bLink(b) : "—");
    $app.innerHTML = `${head("market", `${tr("委託", "Commission")} #${c.id}`)}
      <p style="margin:-8px 0 16px">${badge(COMMISSION, c.status)}</p>
      <div class="card"><div class="bg-flow">${flow}</div></div>
      <div class="bg-split" style="margin-top:16px">
        <div class="card main"><div class="card-h"><h2>${tr("內容", "Details")}</h2></div>${kv([
          [tr("委託方", "Client"), anyLink(c.client)],
          [tr("承接方", "Provider"), c.provider !== ZERO ? anyLink(c.provider) : c.assignee !== ZERO ? `${tr("指定給", "assigned to")} ${anyLink(c.assignee)}` : `<span class="muted">${tr("公開徵求中", "open to all")}</span>`],
          [tr("報酬", "Reward"), nn(c.reward)],
          [tr("承接保證金", "Deposit"), nn(c.deposit)],
          [tr("說明的雜湊", "Spec hash"), `<span class="mono break">${esc(c.spec)}</span>`],
          [tr("交付的雜湊", "Result hash"), /^0x0+$/.test(c.result) ? `<span class="muted">${tr("還沒交付", "not delivered")}</span>` : `<span class="mono break">${esc(c.result)}</span>`],
          [tr("爭議", "Dispute"), c.case ? `${caseLink(c.case.id)} · ${badge(CASE_STATUS, c.case.status)} · ${votes(c.case)}` : `<span class="muted">${tr("沒有", "none")}</span>`],
          [tr("裁定給承接方", "Awarded to provider"), c.status === 8 ? `${c.awardPct}%` : "—"],
        ])}<div class="bg-note muted">${tr("說明與交付的內容以雙方的金鑰加密，不在鏈上；這裡只顯示雜湊。", "The spec and the delivery are encrypted between the parties and kept off chain; only their hashes are shown.")}</div></div>
        <div class="card side"><div class="card-h"><h2>${tr("時間", "Times")}</h2></div>${kv([
          [tr("發布", "Posted"), t(c.posted)], [tr("交付期限", "Delivery window"), c.deliverBlocks ? `${num(c.deliverBlocks)} ${tr("個區塊", "blocks")}` : "—"],
          [tr("承接", "Taken"), t(c.accepted)], [tr("交付", "Delivered"), t(c.delivered)], [tr("退件", "Rejected"), t(c.rejected)],
        ])}</div>
      </div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("事件", "Events")}</h2></div><div class="list">${c.events.length ? c.events.map(eventRow).join("") : empty()}</div></div>`;
  }

  async function hire(id) {
    const h = await api("borg/hire/" + encodeURIComponent(id));
    $app.innerHTML = `${head("market", `${tr("雇用", "Hire")} #${h.id}`)}
      <p style="margin:-8px 0 16px">${badge(HIRE, h.status)}</p>
      <div class="grid stats">
        ${stat(tr("日薪", "Daily wage"), nn(h.daily), "")}
        ${stat(tr("已付天數", "Days paid"), `${h.paid} / ${h.days}`, "")}
        ${stat(tr("預算", "Budget"), nn(h.budget), "")}
      </div>
      <div class="card">${kv([
        [tr("雇主", "Employer"), anyLink(h.employer)], ["drone", anyLink(h.drone)],
        [tr("開始於第", "Starts in epoch"), h.start ? `${h.start} ${tr("期", "")}` : "—"], [tr("結束於第", "Ends in epoch"), h.endAt ? `${h.endAt} ${tr("期", "")}` : "—"],
        [tr("工作範圍的雜湊", "Scope hash"), `<span class="mono break">${esc(h.scope)}</span>`],
      ])}</div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("事件", "Events")}</h2></div><div class="list">${h.events.length ? h.events.map(eventRow).join("") : empty()}</div></div>`;
  }

  // Info: (20261219 - Luphia) ---------- jury ----------
  async function jury(q) {
    const kind = q.get("kind") || "", status = q.get("status") || "", page = Number(q.get("page") || 0);
    const c = await api(`borg/cases?kind=${encodeURIComponent(kind)}&status=${encodeURIComponent(status)}&page=${page}`);
    const sel = (id, map, cur, f) => `<select id="${id}"><option value="">${tr("全部", "All")}</option>${Object.entries(map).map(([k, v]) => `<option value="${k}" ${k === cur ? "selected" : ""}>${f(v)}</option>`).join("")}</select>`;
    $app.innerHTML = `${head("jury", tr("陪審", "Jury"), tr("抽樣審核、委託爭議、檢舉與 Locutus 詐欺由隨機抽出的 drone 陪審；結案前不公開誰投了什麼，只顯示已投票的人數。", "Audits, commission disputes, reports and Locutus fraud are judged by randomly drawn drones. Until a case closes only the number of votes is shown, not who voted what."))}
      <div class="card"><div class="card-h"><h2>${tr("案件", "Cases")} <span class="badge">${num(c.total)}</span></h2>
        <form id="bg-f" style="display:flex;gap:8px;flex-wrap:wrap"><label class="muted">${tr("種類", "Kind")} ${sel("bg-k", CASE_KIND, kind, ([zh, en]) => tr(zh, en))}</label><label class="muted">${tr("狀態", "Status")} ${sel("bg-st", CASE_STATUS, status, ([, zh, en]) => tr(zh, en))}</label></form></div>
        ${caseTable(c.cases, false)}${pager(`/borg/jury?kind=${kind}&status=${status}&`, page, c)}</div>`;
    document.getElementById("bg-f").onchange = () => { history.pushState(null, "", `/borg/jury?kind=${document.getElementById("bg-k").value}&status=${document.getElementById("bg-st").value}`); route(); };
  }

  async function juryCase(id) {
    const c = await api("borg/case/" + encodeURIComponent(id));
    const closed = c.status === 3;
    const subject = c.commission ? `${tr("委託", "commission")} ${cLink(c.commission)}` : `<span class="mono break">${esc(c.subject)}</span>`;
    $app.innerHTML = `${head("jury", `${tr("案件", "Case")} #${c.id}`)}
      <p style="margin:-8px 0 16px;display:flex;gap:8px;flex-wrap:wrap;align-items:center">${badge(CASE_STATUS, c.status)}<span class="muted">${caseKind(c.kind)} · ${tr("第", "level")} ${c.level} ${tr("層", "")}${c.parent ? ` · ${tr("上訴自", "appeal of")} ${caseLink(c.parent)}` : ""}${c.appeal ? ` · ${tr("已上訴到", "appealed to")} ${caseLink(c.appeal)}` : ""}</span></p>
      <div class="grid stats">
        ${stat(tr("已投票", "Voted"), `${c.voted} / ${c.jurors.length}`, closed ? "" : tr("結案後才公開各自的投票", "individual votes are shown once closed"))}
        ${stat(tr("期限", "Deadline"), c.deadline ? bLink(c.deadline) : "—", tr("區塊", "block"))}
        ${stat(tr("這一層的結果", "This level"), c.status >= 2 ? outcomeText(c.kind, c.outcome) : `<span class="muted">${tr("審理中", "open")}</span>`, "")}
        ${stat(tr("最終結果", "Final"), closed ? outcomeText(c.kind, c.finalOutcome || c.outcome) : `<span class="muted">${tr("未結案", "not closed")}</span>`, "")}
      </div>
      <div class="bg-split">
        <div class="card main"><div class="card-h"><h2>${tr("陪審", "Jurors")}</h2></div>
          ${c.jurors.length ? `<div class="bg-scroll"><table class="tbl"><thead><tr><th>#</th><th>${tr("陪審（Juror）", "Juror")}</th><th>${tr("投票", "Vote")}</th></tr></thead><tbody>${c.jurors.map((j, i) => `<tr><td>${i + 1}</td><td>${dLink(j.address)}</td><td>${closed ? (j.vote ? outcomeText(c.kind, j.vote) : `<span class="muted">${tr("未投票", "did not vote")}</span>`) : `<span class="muted">${tr("結案後公開", "shown once closed")}</span>`}</td></tr>`).join("")}</tbody></table></div>` : empty(tr("由平台裁定（沒有陪審）", "Ruled by the platform (no jurors)"))}
          ${c.replaced.length ? `<div class="bg-note">${tr("迴避與替補", "Recusals")}：${c.replaced.map((r) => `${dLink(r.recused)} → ${dLink(r.juror)}`).join(SEP())}</div>` : ""}</div>
        <div class="card side"><div class="card-h"><h2>${tr("主題", "Subject")}</h2></div>${kv([
          [tr("種類", "Kind"), caseKind(c.kind)], [tr("主題", "Subject"), subject],
          [tr("開啟", "Opened"), c.openedBlock ? `${bLink(c.openedBlock)} · ${ago(c.openedTime)}` : "—"],
        ])}</div>
      </div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("事件", "Events")}</h2></div><div class="list">${c.events.length ? c.events.map(eventRow).join("") : empty()}</div></div>`;
  }

  // Info: (20261219 - Luphia) ---------- directives ----------
  async function directives() {
    const d = await api("borg/directives");
    const p = d.platform;
    $app.innerHTML = `${head("directives", tr("指令", "Directives"), tr("平台指令約束所有 drone；持有者指令只約束自己名下的那一隻。版本只增不減，鏈上留著目前的全文，歷史版本取自發布的交易。", "The platform directive binds every drone; an owner directive binds that owner's drone. Versions only go up; the chain keeps the current text, and older versions come from the publishing transactions."))}
      <div class="bg-split">
        <div class="card main"><div class="card-h"><h2>${tr("平台指令", "Platform directive")}</h2>${p.version ? `<span class="muted">v${p.version} · ${bLink(p.block)}</span>` : ""}</div>${p.version ? directiveText(p.text) : empty(tr("沒有有效的平台指令", "No platform directive in force"))}</div>
        <div class="card side"><div class="card-h"><h2>${tr("歷史版本", "Versions")}</h2></div>
          ${p.versions.length ? `<div class="list">${p.versions.map((v) => `<div class="row"><div class="main"><a href="/borg/directive/platform/${v.version}">v${v.version}</a>${v.version === p.version ? ` <span class="badge ok">${tr("目前", "current")}</span>` : ""}<div class="muted" style="font-size:12px">${bLink(v.block)} · ${ago(v.time)}</div></div></div>`).join("")}</div>` : empty()}</div>
      </div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("持有者指令", "Owner directives")} <span class="badge">${num(d.owners.length)}</span></h2></div>
        ${d.owners.length ? `<div class="bg-scroll"><table class="tbl"><thead><tr><th>drone</th><th>${tr("目前版本", "Current")}</th><th class="r">${tr("版本數", "Versions")}</th><th>${tr("發布於", "Published")}</th></tr></thead><tbody>${d.owners.map((o) => `<tr><td>${dLink(o.drone)}</td><td>${o.version ? `<a href="/borg/directive/${o.drone}/${o.version}">v${o.version}</a>` : `<span class="muted">${tr("已撤回", "revoked")}</span>`}</td><td class="r">${o.versions}</td><td>${o.block ? bLink(o.block) : "—"}</td></tr>`).join("")}</tbody></table></div>` : empty(tr("還沒有持有者發布指令", "No owner has published a directive"))}</div>`;
  }

  // Info: (20261219 - Luphia) Line diff (longest common subsequence); directives are at most 64 KiB.
  function diff(a, b) {
    const x = a.split("\n"), y = b.split("\n");
    if (x.length * y.length > 4e6) return null;
    const L = Array.from({ length: x.length + 1 }, () => new Uint32Array(y.length + 1));
    for (let i = x.length - 1; i >= 0; i--) for (let j = y.length - 1; j >= 0; j--) L[i][j] = x[i] === y[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
    const out = [];
    let i = 0, j = 0;
    while (i < x.length || j < y.length) {
      if (i < x.length && j < y.length && x[i] === y[j]) { out.push(["", x[i]]); i++; j++; }
      else if (i < x.length && (j >= y.length || L[i + 1][j] >= L[i][j + 1])) out.push(["del", x[i++]]);
      else out.push(["add", y[j++]]);
    }
    return out;
  }

  async function directiveVersion(who, version) {
    const d = await api(`borg/directive/${encodeURIComponent(who)}/${encodeURIComponent(version)}`);
    const title = d.kind === 0 ? tr("平台指令", "Platform directive") : tr("持有者指令", "Owner directive");
    const prev = d.previous;
    const lines = prev && prev.text !== null && d.text !== null ? diff(prev.text, d.text) : null;
    $app.innerHTML = `${head("directives", `${title} v${d.version}`)}
      <p style="margin:-8px 0 16px;display:flex;gap:8px;flex-wrap:wrap;align-items:center">${d.current ? `<span class="badge ok">${tr("目前版本", "current")}</span>` : d.revoked ? `<span class="badge">${tr("已撤回", "revoked")}</span>` : `<span class="badge">${tr("舊版", "superseded")}</span>`}<span class="muted">${d.drone ? `drone ${dLink(d.drone)} · ` : ""}${bLink(d.block)} · ${ago(d.time)} · <a class="mono" href="/tx/${d.tx}">${esc(short(d.tx, 8, 6))}</a></span></p>
      <div class="card"><div class="card-h"><h2>${tr("全文", "Text")}</h2></div>${d.text === null ? empty(tr("這個版本不是直接以 publishDirective 發布，讀不到全文", "This version was not published by a direct publishDirective call; its text is not available")) : directiveText(d.text)}</div>
      ${prev ? `<div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("和上一版的差異", "Changes from")} <a href="/borg/directive/${who}/${prev.version}">v${prev.version}</a></h2></div>
        ${lines ? `<div class="bg-diff">${lines.map(([c, l]) => `<div class="${c}">${c === "add" ? "+ " : c === "del" ? "− " : "  "}${esc(l) || "&nbsp;"}</div>`).join("")}</div>` : empty(tr("讀不到其中一版的全文，或文字太長", "One of the texts is not available, or too long to compare"))}</div>` : ""}`;
  }

  // Info: (20261219 - Luphia) ---------- Vinculum ----------
  async function vinculumPage(q) {
    const who = q.get("contributor") || "", fr = q.get("frontier") || "", page = Number(q.get("page") || 0);
    const [v, u, r] = await Promise.all([api("borg/vinculum"), api(`borg/units?contributor=${encodeURIComponent(who)}&frontier=${fr}&page=${page}`), api("borg/repos")]);
    const max = Math.max(1, ...v.perEpoch.map((x) => x.units));
    const recent = v.perEpoch.slice(-14);
    $app.innerHTML = `${head("vinculum", "Vinculum", tr("drone 把有用的工作寫成單元、提交到 Vinculum 倉庫並在鏈上認領；Collective 模型指定之後，單元要先經過前沿檢查（問指定的 Locutus 這是不是模型還不會的），查詢費由補助池補貼。", "Drones write useful work as units, commit them to Vinculum repos and claim them on chain. Once a Collective model is named, a unit first passes a frontier check (the designated Locutus are asked whether the model already knows it), and the query cost is paid back from the subsidy pool."))}
      <div class="grid stats">
        ${stat(tr("認領的單元", "Units claimed"), num(v.units), `${num(v.contributors)} ${tr("位貢獻者", "contributors")}${v.displaced ? `${SEP()}${tr("被取代", "displaced")} ${num(v.displaced)}` : ""}`)}
        ${stat(tr("通過前沿檢查", "Frontier-checked"), num(v.frontierUnits), v.collectiveModel ? `<span class="mono">${esc(v.collectiveModel)}</span>` : tr("還沒指定 Collective 模型", "no Collective model yet"))}
        ${stat(tr("已付查詢補助", "Subsidy paid"), nn(v.subsidyPaid), `${tr("補助池剩", "pool")} ${nn(v.subsidyPool, 0)}`)}
        ${stat(tr("倉庫", "Repos"), num(v.repos), Object.entries(REPO_KIND).filter(([k]) => v.reposByKind[k]).map(([k, [zh, en]]) => `${tr(zh, en)} ${v.reposByKind[k]}`).join(SEP()) || "—")}
        ${stat(tr("訓練基金", "Training fund"), nn(v.training, 0), tr("每一輪訓練在 C2.5 之後", "training rounds come after C2.5"))}
      </div>
      <div class="bg-split">
        <div class="card main" style="padding:14px 16px"><h2 style="margin-bottom:4px">${tr("每期的單元", "Units per epoch")}</h2><div class="muted" style="font-size:12px;margin-bottom:10px">${tr("實心是通過前沿檢查的部分，淡色是入門單元；依認領的區塊分期", "solid: passed a frontier check; light: starter units; epochs from the claim blocks")}</div>
          ${recent.length ? `<div class="bg-bars" role="img" aria-label="${esc(recent.map((x) => `${x.epoch}: ${x.units}`).join(", "))}">${recent.map((x) => `<div style="flex:1;min-width:6px;display:flex;flex-direction:column;justify-content:flex-end;height:${(100 * x.units) / max}%" title="${tr("第", "epoch")} ${x.epoch}: ${x.units} / ${x.frontier}"><div style="flex:${x.units - x.frontier};border-radius:3px 3px 0 0;background:var(--accent-soft);min-height:${x.units - x.frontier ? 2 : 0}px"></div><div style="flex:${x.frontier};background:var(--accent);border-radius:${x.units === x.frontier ? "3px 3px 0 0" : "0"}"></div></div>`).join("")}</div><div class="bg-axis">${recent.map((x) => `<span>${x.epoch}</span>`).join("")}</div>` : empty(tr("還沒有單元", "No units yet"))}</div>
        <div class="card side"><div class="card-h"><h2>${tr("前沿檢查", "Frontier check")}</h2></div>${kv([
          [tr("每個單元問幾個 Locutus", "Locutus asked per unit"), v.params.frontierLocutus],
          [tr("實際問了", "Actually asked"), v.asked.map((n, i) => (n ? `${i}: ${num(n)}` : "")).filter(Boolean).join(SEP()) || "—"],
          [tr("每期補助上限", "Subsidy cap / epoch"), nn(v.params.subsidyCap)],
          [tr("同一模板每期上限", "Per-template cap / epoch"), v.params.templateMax],
        ])}
          ${v.templates.length ? `<div class="bg-note"><div style="font-weight:600;margin-bottom:4px">${tr("最常用的模板", "Top templates")}</div>${v.templates.slice(0, 8).map((t) => `<div style="display:flex;justify-content:space-between;gap:8px"><span class="mono">${esc(short(t.template, 8, 6))}</span><span>${num(t.units)}</span></div>`).join("")}</div>` : ""}</div>
      </div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("單元", "Units")} <span class="badge">${num(u.total)}</span></h2>
        <label class="muted"><input type="checkbox" id="bg-fr" ${fr === "1" ? "checked" : ""}> ${tr("只看通過前沿檢查的", "frontier-checked only")}</label></div>
        ${who ? `<div class="bg-note">${tr("貢獻者", "Contributor")} ${dLink(who)} · <a href="/borg/vinculum">${tr("看全部", "show all")}</a></div>` : ""}
        ${unitTable(u.units, !who)}${pager(`/borg/vinculum?contributor=${who}&frontier=${fr}&`, page, u)}</div>
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("倉庫", "Repos")} <span class="badge">${num(r.total)}</span></h2></div>${repoTable(r.repos)}</div>
      <div class="bg-note muted">${v.note ? tr("統計來自這個節點索引保留的認領（最近 20 萬筆）。Hive 打賞與每一輪訓練要等協定在 C2.5 之後加上。", "Statistics come from the claims this node's index keeps (the last 200,000). Hive tips and training rounds wait for the protocol, after C2.5.") : ""}</div>`;
    document.getElementById("bg-fr").onchange = (e) => { history.pushState(null, "", `/borg/vinculum?contributor=${who}&frontier=${e.target.checked ? 1 : ""}`); route(); };
  }
  function repoTable(rows) {
    if (!rows.length) return empty(tr("沒有倉庫", "No repos"));
    return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("名稱", "Name")}</th><th>${tr("種類", "Kind")}</th><th class="bg-hide">${tr("擁有者", "Owner")}</th><th class="r bg-hide">${tr("推送", "Pushes")}</th><th class="r">${tr("單元", "Units")}</th><th class="bg-hide">${tr("更新", "Updated")}</th></tr></thead><tbody>
      ${rows.map((x) => `<tr><td>${rLink(x.id, x.name)}${x.private ? ` <span class="badge">${tr("私人", "private")}</span>` : ""}</td><td>${repoKind(x.kind)}</td><td class="bg-hide">${dLink(x.owner)}</td><td class="r bg-hide">${x.pushes ?? "—"}</td><td class="r">${x.units ?? "—"}</td><td class="bg-hide">${x.updated ? bLink(x.updated) : "—"}</td></tr>`).join("")}
    </tbody></table></div>`;
  }
  async function repoPage(id, q) {
    const page = Number(q.get("page") || 0);
    const r = await api(`borg/repo/${encodeURIComponent(id)}?page=${page}`);
    $app.innerHTML = `${head("vinculum", `${tr("倉庫", "Repo")} ${esc(r.name || "")}`)}
      <p style="margin:-8px 0 16px;display:flex;gap:8px;flex-wrap:wrap;align-items:center"><span class="badge acc">${repoKind(r.kind)}</span>${r.private ? `<span class="badge">${tr("私人（內容加密）", "private (encrypted)")}</span>` : `<span class="badge ok">${tr("公開", "public")}</span>`}<span class="muted">${tr("擁有者", "owner")} ${dLink(r.owner)} · ${tr("授權", "license")} ${esc(r.license || "—")}</span></p>
      <div class="grid stats">${stat(tr("推送", "Pushes"), r.pushes ?? "—", tr("本節點索引以來", "since this node's index started"))}${stat(tr("認領的單元", "Units"), r.units ?? "—", "")}${stat(tr("最後更新", "Updated"), r.updated ? bLink(r.updated) : "—", tr("區塊", "block"))}</div>
      <div class="bg-split">
        <div class="card main"><div class="card-h"><h2>${tr("目前狀態", "State")}</h2></div>${kv([
          [tr("倉庫編號", "Repo id"), `<span class="mono break">${esc(r.id)}</span>${copyBtn(r.id)}`],
          [tr("清單（manifest）", "Manifest"), hash(r.manifest)], [tr("根", "Root"), hash(r.root)],
        ])}<div class="bg-note muted">${tr("倉庫的內容放在 IPFS，鏈上只有清單與根的雜湊；私人倉庫的內容以擁有者的金鑰加密。", "A repo's content lives on IPFS; the chain holds the hashes of its manifest and root. A private repo's content is encrypted with its owner's key.")}</div></div>
        <div class="card side"><div class="card-h"><h2>${tr("最近的推送", "Recent pushes")}</h2></div>${r.pushLog.length ? `<div class="list">${r.pushLog.slice().reverse().map((p) => `<div class="row"><div class="main"><span class="mono">${esc(short(p.manifest, 8, 6))}</span> · ${num(p.commits)} commits<div class="muted" style="font-size:12px">${bLink(p.block)} · ${ago(p.time)}</div></div></div>`).join("")}</div>` : empty()}</div>
      </div>
      ${r.retractions.length ? `<div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("撤回", "Retractions")}</h2></div><div class="list">${r.retractions.map(eventRow).join("")}</div></div>` : ""}
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("單元", "Units")} <span class="badge">${num(r.recentUnits.total)}</span></h2></div>${unitTable(r.recentUnits.units, true)}${pager(`/borg/repo/${r.id}?`, page, r.recentUnits)}</div>`;
  }
  async function unitPage(id) {
    const u = await api("borg/unit/" + encodeURIComponent(id));
    const f = u.frontier;
    $app.innerHTML = `${head("vinculum", tr("單元", "Unit"))}
      <p style="margin:-8px 0 16px" class="mono break">${esc(u.unit)}${copyBtn(u.unit)}</p>
      <div class="bg-split">
        <div class="card main"><div class="card-h"><h2>${tr("認領", "Claim")}</h2>${u.displaced ? `<span class="badge warn">${tr("取代了", "displaced")} ${dLink(u.displaced)}</span>` : ""}</div>${kv([
          [tr("貢獻者", "Contributor"), dLink(u.contributor)],
          [tr("倉庫", "Repo"), rLink(u.repo)],
          ["commit", hash(u.commit)],
          [tr("承諾於區塊", "Promised at"), u.promisedAt ? bLink(u.promisedAt) : "—"],
          [tr("認領於", "Claimed at"), u.claimedBlock ? `${bLink(u.claimedBlock)} · ${ago(u.claimedTime)}${u.tx ? ` · <a class="mono" href="/tx/${u.tx}">${esc(short(u.tx, 8, 6))}</a>` : ""}` : "—"],
        ])}<div class="bg-note muted">${tr("先在鏈上承諾 keccak256(單元 ‖ 自己)，下一個區塊之後才能認領；同一個單元以較早的承諾認領者為準。", "A contributor first promises keccak256(unit ‖ itself) on chain and claims in a later block; the earliest promise wins a unit.")}</div></div>
        <div class="card side"><div class="card-h"><h2>${tr("前沿檢查", "Frontier check")}</h2></div>${f ? kv([
          [tr("模板", "Template"), hash(f.template)], [tr("紀錄", "Record"), hash(f.record)],
          [tr("問了幾個 Locutus", "Locutus asked"), f.asked], [tr("查詢補助", "Subsidy"), nn(f.subsidy, 4)],
        ]) : empty(tr("沒有經過前沿檢查（入門單元，或認領時還沒指定 Collective 模型）", "No frontier check (a starter unit, or claimed before a Collective model was named)"))}</div>
      </div>`;
  }

  // Info: (20261219 - Luphia) Global search: drones, owners, Locutus and `commission 3` / `case 7` / `hire 2` land on the Borg pages.
  EXT.search = async (q) => {
    if (!/^0x[0-9a-fA-F]{40}$/.test(q) && !/^0x[0-9a-fA-F]{64}$/.test(q) && !/^(commission|case|hire|委託|案件|雇用)\s*[#:]?\s*\d+$/i.test(q)) return null;
    try { return (await api("borg/search?q=" + encodeURIComponent(q))).path; } catch (_) { return null; }
  };

  EXT.pages.borg = async (parts, q) => {
    style();
    await page(parts, q);
    // Info: (20261219 - Luphia) On a phone the tab strip scrolls sideways: bring the current tab into view.
    const on = $app.querySelector(".bg-tabs a.on");
    if (on) on.parentElement.scrollLeft = on.offsetLeft - on.parentElement.offsetLeft - 16;
  };

  async function page(parts, q) {
    const [p, a] = parts;
    if (!p) return overview();
    if (p === "drones") return drones(q);
    if (p === "drone" && a) return drone(a);
    if (p === "owner" && a) return owner(a);
    if (p === "economy") return economy();
    if (p === "locutus") return locutus(a);
    if (p === "events") return events(q);
    if (p === "market") return market(q);
    if (p === "commission" && a) return commission(a);
    if (p === "hire" && a) return hire(a);
    if (p === "jury") return jury(q);
    if (p === "case" && a) return juryCase(a);
    if (p === "directives") return directives();
    if (p === "directive" && a && parts[2]) return directiveVersion(a, parts[2]);
    if (p === "vinculum") return vinculumPage(q);
    if (p === "repo" && a) return repoPage(a, q);
    if (p === "unit" && a) return unitPage(a);
    $app.innerHTML = `${tabs("")}<div class="empty">${tr("沒有這個頁面", "No such page")}</div>`;
  }
})();
