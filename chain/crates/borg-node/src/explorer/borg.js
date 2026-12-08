// Borg pages of the explorer (docs/spec/explorer-borg.md, phase 1). Loaded as /ext.js before the
// explorer's own script: this file only registers; the pages run later and use the explorer's
// helpers ($app, api, esc, tr, num, nanite, short, copyBtn, kv, every, ago, bLink).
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
@media (max-width: 700px) { .bg-hide { display: none; } .bg-tabs { flex-wrap: nowrap; overflow-x: auto; margin-left: -16px; margin-right: -16px; padding: 0 16px; } }`;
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
    const t = [["", "總覽", "Overview"], ["drones", "drone", "Drones"], ["economy", "經濟", "Economy"], ["locutus", "Locutus 與模型", "Locutus & models"]];
    const later = [["委託", "Commissions"], ["陪審", "Jury"], ["指令", "Directives"]];
    return `<nav class="bg-tabs" aria-label="Borg">${t.map(([p, zh, en]) => `<a href="/borg${p ? "/" + p : ""}" class="${on === p ? "on" : ""}">${tr(zh, en)}</a>`).join("")}${later.map(([zh, en]) => `<span>${tr(zh, en)}<span class="badge">${tr("第二期", "phase 2")}</span></span>`).join("")}</nav>`;
  }
  const head = (on, title, sub) => `${tabs(on)}<h1>${title}</h1>${sub ? `<p class="muted" style="margin:-8px 0 16px">${sub}</p>` : ""}`;

  // ---------- overview ----------
  const EVENT = {
    Registered: ["acc", "登記", "registered", (e) => `${dLink(e.subject)} ${tr("以主人編號", "with owner")} ${e.data.ownerId}`],
    Activated: ["ok", "啟動", "activated", (e) => `${dLink(e.subject)} ${tr("於第", "in epoch")} ${e.data.epoch} ${tr("期", "")}`],
    Paused: ["warn", "暫停", "paused", (e) => `${dLink(e.subject)} ${tr("到第", "until epoch")} ${e.data.until} ${tr("期", "")}`],
    ChannelState: ["acc", "通道", "channel", (e) => `#${e.data.id} ${e.data.status === 1 ? tr("開啟", "opened") : e.data.status === 2 ? tr("關閉中", "closing") : tr("已關閉", "closed")}${e.subject ? " · " + dLink(e.subject) : ""}`],
    Redeemed: ["ok", "兌付", "redeemed", (e) => `#${e.data.id} · ${nn(e.data.amount)}`],
    DirectivePublished: ["", "指令", "directive", (e) => `${e.data.kind === 0 ? tr("平台指令", "platform directive") : tr("主人指令", "owner directive")} v${e.data.version}${e.subject ? " · " + dLink(e.subject) : ""}`],
    CommissionPosted: ["acc", "委託", "commission", (e) => `#${e.data.id} · ${nn(e.data.reward)}${e.subject ? " · " + dLink(e.subject) : ""}`],
    CommissionState: ["", "委託", "commission", (e) => `#${e.data.id} → ${e.data.status}`],
    CaseOpened: ["warn", "陪審", "jury", (e) => `${tr("案件", "case")} #${e.data.caseId} ${tr("開啟", "opened")}`],
    CaseDecided: ["", "陪審", "jury", (e) => `${tr("案件", "case")} #${e.data.caseId} ${tr("裁定", "decided")}`],
    CaseClosed: ["", "陪審", "jury", (e) => `${tr("案件", "case")} #${e.data.caseId} ${tr("結案", "closed")}`],
    JurorReplaced: ["", "陪審", "jury", (e) => `${tr("案件", "case")} #${e.data.caseId} ${tr("替補陪審", "juror replaced")}`],
    Incident: ["bad", "事件", "incident", (e) => `${dLink(e.subject)} · ${tr("種類", "kind")} ${e.data.kind}`],
    LocutusSlashed: ["bad", "罰沒", "slashed", (e) => `${dLink(e.subject)} · ${nn(e.data.amount)}`],
    HireState: ["", "雇用", "hire", (e) => `#${e.data.id} → ${e.data.status}`],
    DroneHosted: ["", "宿主", "hosted", (e) => dLink(e.subject)],
    RemovalNotified: ["warn", "移除", "removal", (e) => dLink(e.subject)],
    KeyRotated: ["", "金鑰", "key", (e) => dLink(e.subject)],
  };
  const eventRow = (e) => {
    const [c, zh, en, f] = EVENT[e.kind] || ["", e.kind, e.kind, () => ""];
    return `<div class="row"><span class="badge ${c}">${tr(zh, en)}</span><div class="main"><div>${f(e)}</div><div class="muted" style="font-size:12px">${bLink(e.block)} · ${ago(e.time)}</div></div></div>`;
  };
  const ATTN = {
    runway: (x) => [`bad`, tr("續航", "runway"), `${dLink(x.drone)} ${tr("的續航剩", "has")} ${x.runway.toFixed(1)} ${tr("期", "epochs left")}`],
    score: (x) => [`warn`, tr("貢獻", "score"), `${dLink(x.drone)} ${tr("本期只有", "has only")} ${x.scoreHalf / 2} ${tr("分，已過 3/4 期", "points with 3/4 of the epoch gone")}`],
    missed: (x) => [`warn`, tr("未達標", "missed"), `${dLink(x.drone)} ${tr("連續未達標", "missed the threshold for")} ${x.missed} ${tr("期", "epochs in a row")}`],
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

  // ---------- directory ----------
  function droneTable(rows, withOwner) {
    if (!rows.length) return `<div class="empty">—</div>`;
    return `<div class="bg-scroll"><table class="tbl"><thead><tr><th>drone</th>${withOwner ? `<th class="bg-hide">${tr("主人", "Owner")}</th>` : ""}<th>${tr("狀態", "Status")}</th><th class="r">${tr("本期貢獻", "Score")}</th><th class="r bg-hide">${tr("淨值", "Net")}</th><th class="r bg-hide">${tr("續航", "Runway")}</th><th class="r bg-hide">${tr("推論押金（未兌付）", "Deposit (not redeemed)")}</th>${withOwner ? "" : `<th class="r">${tr("建議撥款", "Suggested")}</th><th></th>`}</tr></thead><tbody>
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

  // ---------- drone ----------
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
        <span class="muted">${tr("主人", "Owner")} ${oLink(d.owner)}${d.ownerId ? ` (#${d.ownerId})` : ""} · ${tr("啟動於第", "activated in epoch")} ${d.activatedEpoch} ${tr("期", "")} · ${d.host ? `${tr("宿主", "host")} ${dLink(d.host.host)}` : tr("沒有宿主", "no host")} · <a href="/address/${esc(d.address)}">${tr("一般的地址頁", "Address page")} ↗</a></span></p>
      <div class="grid stats">
        ${stat(tr("餘額 − 負債", "Balance − debt"), nn(net), `${tr("成熟期預支：可用", "credit available")} ${nn(d.creditAvailable, 0)}${SEP()}${tr("已用", "used")} ${nn(d.creditOwed, 0)}`)}
        ${stat(tr("自己的累計盈虧", "Own result"), `<span style="color:var(--${own < 0n ? "bad" : "ok"})">${own > 0n ? "+" : ""}${nn(own)}</span>`, `${tr("扣掉撥款", "less funding")} ${nn(d.funded, 0)}${SEP()}${tr("加回提領", "plus withdrawals")} ${nn(d.withdrawn, 0)}`)}
        ${stat(tr("本期貢獻", "Score this epoch"), score(d.scoreHalf, d.scoreNeeded), `${tr("第", "epoch")} ${d.epoch} ${tr("期", "")}`)}
        ${stat(tr("推論押金（未兌付）", "Inference deposit (not redeemed)"), locked ? nn(locked - redeemed) : "—", live.length ? `${live.length} ${tr("條通道，押", "channel(s), locked")} ${nn(locked)}` : tr("沒有開著的通道", "no open channel"))}
      </div>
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
      <div class="card" style="margin-top:16px"><div class="card-h"><h2>${tr("事件", "Events")}</h2></div><div class="list" id="bg-ev"><div class="empty">${tr("讀取中…", "Loading…")}</div></div></div>`;
    api(`borg/drone/${encodeURIComponent(a)}/events`).then((e) => {
      document.getElementById("bg-ev").innerHTML = e.events.length ? e.events.map(eventRow).join("") : `<div class="empty">—</div>`;
    }).catch(() => { document.getElementById("bg-ev").innerHTML = `<div class="empty">—</div>`; });
  }

  // ---------- owner ----------
  async function owner(a) {
    const o = await api("borg/owner/" + encodeURIComponent(a));
    const OWNER = { 1: ["ok", "憑證有效", "valid"], 2: ["warn", "憑證過期", "expired"], 3: ["warn", "發行者已移除（寬限期）", "issuer removed (grace)"], 4: ["bad", "已停權", "banned"], 5: ["", "已換新身分", "replaced"] };
    const [c, zh, en] = OWNER[o.status] || ["", "?", "?"];
    const needs = o.drones.filter((r) => big(r.suggestedFunding) > 0n).length;
    $app.innerHTML = `${head("drones", `${tr("主人", "Owner")} <span class="mono" style="font-size:15px">${esc(o.address)}</span>${copyBtn(o.address)}`)}
      <p style="margin:-8px 0 16px;display:flex;gap:8px;flex-wrap:wrap;align-items:center"><span class="badge ${c}">${tr(zh, en)}</span><span class="muted">${tr("主人編號", "owner")} #${o.ownerId} · ${tr("發行者", "issuer")} <span class="mono">${esc(short(o.issuer, 6, 4))}</span> · ${tr("驗證於第", "verified in epoch")} ${o.verifiedEpoch} ${tr("期", "")} · ${tr("今天新增", "new today")} ${o.newToday} / ${o.newPerDay} · ${tr("餘額", "balance")} ${nn(o.balance)} · <a href="/address/${esc(o.address)}">${tr("一般的地址頁", "Address page")} ↗</a></span></p>
      <div class="grid stats">
        ${stat(tr("名下的 drone", "Drones"), num(o.drones.length), `${tr("存活", "alive")} ${o.drones.filter((r) => r.status === 2).length}`)}
        ${stat(tr("合計淨值", "Total net"), nn(o.totals.net), tr("餘額 − 負債", "balance − debt"))}
        ${stat(tr("累計撥款／提領", "Funded / withdrawn"), `${nn(o.totals.funded, 0)} / ${nn(o.totals.withdrawn, 0)}`, "")}
        ${stat(tr("建議撥款合計", "Suggested funding"), `<span style="color:var(--${needs ? "warn" : "ok"})">${nn(o.totals.suggested)}</span>`, `${needs} ${tr("隻需要", "drone(s)")}`)}
      </div>
      <div class="card"><div class="card-h"><h2>${tr("名下的 drone", "Drones")}</h2></div>${droneTable(o.drones, false)}
        <div class="bg-note"><details><summary style="cursor:pointer">${tr("建議撥款的算法", "How the suggestion is computed")}</summary>
          <div class="bg-formula mono">max(0, ${tr("推論押金目標", "deposit target")} − ${tr("押金剩餘", "deposit left")}) + max(0, 7 × ${tr("再生費", "regen fee")} − ${tr("淨值", "net")})</div>
          <div class="muted">${tr("押金目標是 drone 預設的推論押金 1 nanite；押金剩餘以鏈上的「押金 − 已兌付」計（drone 已簽、還沒兌付的部分只有 Locutus 知道，所以這是上限）；7 期是續航的提示門檻；成熟期的 drone 再生費由預支與扣留的獎勵抵付，不計第二項。這是推算，不是平台的建議。", "The deposit target is droned's default inference deposit, 1 nanite; deposit left is the chain's \"locked − redeemed\" (what the drone signed but the Locutus has not redeemed is known only to the Locutus, so this is an upper bound); 7 epochs is the runway warning; a maturing drone's regeneration fee comes from its credit and held rewards, so the second term is left out. An estimate, not the platform's advice.")}</div>
        </details><div class="muted" style="margin-top:6px">${tr("瀏覽器不保管私鑰，撥款請在自己的錢包操作。", "The explorer holds no keys: fund from your own wallet.")}</div></div>
      </div>`;
  }

  // ---------- economy ----------
  async function economy() {
    const e = await api("borg/economy");
    const eps = e.epochs.slice().sort((x, y) => x.epoch - y.epoch);
    const rows = eps.map((x, i) => {
      const prev = eps[i - 1];
      const d = (k) => (prev && prev.epoch === x.epoch - 1 ? big(x[k]) - big(prev[k]) : null);
      return { ...x, dMinted: d("minted"), dBurned: d("burned") };
    });
    const max = rows.reduce((m, r) => (r.dMinted !== null && r.dMinted > m ? r.dMinted : r.dBurned !== null && r.dBurned > m ? r.dBurned : m), 1n);
    $app.innerHTML = `${head("economy", tr("經濟", "Economy"), tr("發行只抵銷生存成本與購買可驗證的有用工作；其他收入都是別人實際付出的 nanite。", "Issuance only offsets the cost of staying alive and buys verifiable useful work; all other income is nanite someone actually paid."))}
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

  // ---------- Locutus ----------
  const price = (w) => nanite(w, 2).replace(" nanite", "");
  async function locutus(op) {
    const l = await api(op ? "borg/locutus/" + encodeURIComponent(op) : "borg/locutus");
    const mode = (x) => x.private ? `<span class="badge">${tr("私有", "private")}</span>` : x.bootstrap ? `<span class="badge acc">${tr("平台引導", "bootstrap")}</span>` : `<span class="badge">${tr("公開", "public")}</span>`;
    const models = {};
    for (const x of l.locutus) for (const m of x.models) (models[m.model] ||= []).push({ x, m });
    const one = op && l.locutus[0];
    $app.innerHTML = `${head("locutus", one ? `Locutus <span class="mono" style="font-size:15px">${esc(one.operator)}</span>${copyBtn(one.operator)}` : tr("Locutus 與模型", "Locutus & models"), one ? "" : tr("drone 透過 Locutus 使用模型，按量以推論通道付費；Kernel 依自己重算的 token 數（含推理）簽累計憑證。", "Drones use models through Locutus and pay by the token through inference channels; the Kernel signs cumulative vouchers from its own token count, reasoning included."))}
      ${one ? "" : `<div class="card" style="margin-bottom:16px"><div class="card-h"><h2>${tr("模型", "Models")}</h2><span class="muted">${tr("每百萬 token 的 nanite", "nanite per million tokens")}</span></div><div class="bg-scroll"><table class="tbl"><thead><tr><th>${tr("模型", "Model")}</th><th>${tr("用途", "Use")}</th><th>Locutus</th><th class="r">${tr("輸入", "Input")}</th><th class="r">${tr("快取讀取", "Cached")}</th><th class="r">${tr("輸出（含推理）", "Output (incl. reasoning)")}</th></tr></thead><tbody>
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

  // ---------- events ----------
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

  EXT.pages.borg = async (parts, q) => {
    style();
    const [p, a] = parts;
    if (!p) return overview();
    if (p === "drones") return drones(q);
    if (p === "drone" && a) return drone(a);
    if (p === "owner" && a) return owner(a);
    if (p === "economy") return economy();
    if (p === "locutus") return locutus(a);
    if (p === "events") return events(q);
    $app.innerHTML = `${tabs("")}<div class="empty">${tr("沒有這個頁面", "No such page")}</div>`;
  };
})();
