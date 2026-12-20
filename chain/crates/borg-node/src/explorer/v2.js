// Info: (20261220 - Luphia) Explorer v2 is installed alongside the original proof, storage and ecosystem routes.
(() => {
  "use strict";
  const sheet = document.createElement("link");
  sheet.rel = "stylesheet";
  sheet.href = "/assets/explorer.css";
  document.head.append(sheet);
  const svg = {
    home: "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
    block: "M12 2 3 7v10l9 5 9-5V7z M3 7l9 5 9-5M12 12v10M7 5l9 5",
    tx: "M3 6h18l-4-4 M21 18H3l4 4",
    income: "M3 20h18 M6 16v-5 M12 16V4 M18 16V8",
    ecosystem:
      "M12 7 6 16 M12 7l6 9 M8 18h8 M15 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0 M8 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0 M22 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
    seal: "M12 2 3 5v6q0 7 9 11 9-4 9-11V5z M8 11l3 3 5-6",
    arrow: "M3 12h17m-7-7 7 7-7 7",
    search: "M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0 M15 15l6 6",
    time: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0 M12 6v6l4 2",
    cpu: "M5 5h14v14H5z M9 9h6v6H9z M9 2v3 M15 2v3 M9 19v3 M15 19v3 M2 9h3 M2 15h3 M19 9h3 M19 15h3",
    storage:
      "M4 6a8 3.5 0 1 0 16 0 8 3.5 0 1 0-16 0 M4 6v12a8 3.5 0 1 0 16 0V6 M4 12a8 3.5 0 1 0 16 0",
    data: "M2 7l10-5 10 5-10 5z M2 12l10 5 10-5 M2 17l10 5 10-5",
    world:
      "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0 M2 12h20 M12 2q-9 10 0 20 9-10 0-20",
  };
  const icon = (i, n = 18) =>
    `<svg aria-hidden="true" width="${n}" height="${n}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="${svg[i]}"/></svg>`;
  const $ = (id) => document.getElementById(id);
  const L = (z, e) => tr(z, e);
  const mono = (url, v) =>
    `<a class="mono" title="${esc(v)}" href="${esc(url)}">${esc(short(v, 8, 6))}</a>`;
  const addr = (v) =>
    v ? mono("/address/" + v, v) : L("建立合約", "Contract creation");
  const amount = (v) => (v == null ? "—" : nanite(v, 18).replace(" BOLT", ""));
  const fmt = (v, d = 2) =>
    v == null
      ? "—"
      : Number(v).toLocaleString(lang === "zh" ? "zh-TW" : "en-US", {
          maximumFractionDigits: d,
        });
  const empty = (s) => `<div class="vx-empty">${esc(s)}</div>`;
  const note = (s) => `<p class="vx-note" role="status">${esc(s)}</p>`;
  const head = (title, link, more = L("查看全部", "View all")) =>
    `<div class="vx-head"><h2>${title}</h2>${link ? `<a href="${link}">${more} ${icon("arrow", 15)}</a>` : ""}</div>`;
  const stamp = (ok, yes, no) =>
    `<span class="vx-badge ${ok ? "good" : "wait"}">${ok ? yes : no}</span>`;
  const final = (n) =>
    stamp(n, L("已確定", "Finalized"), L("確認中", "Pending"));
  const unit = (v, n) => `<b>${v}</b> <small>${n}</small>`;
  const symbol = (i, tone = 0) =>
    `<span class="vx-symbol tone-${tone}">${icon(i, 20)}</span>`;
  const pages = [
    ["", "home", "總覽", "Overview"],
    ["blocks", "block", "區塊", "Blocks"],
    ["transactions", "tx", "交易", "Transactions"],
    ["income", "income", "收益", "Income"],
    ["ecosystem", "ecosystem", "生態系", "Ecosystem"],
    ["verify", "seal", "存證", "Records"],
  ];
  let serial = 0;
  const current = (id) => id === serial;
  const safe = async (p) => {
    try {
      return await p;
    } catch {
      return null;
    }
  };
  const choices = () => [
    [
      "validator",
      "seal",
      L("驗證節點", "Validation"),
      L("協定發行", "Protocol issuance"),
    ],
    [
      "storage",
      "storage",
      L("儲存服務", "Storage"),
      L("訂單租金毛額", "Gross rent"),
    ],
    [
      "inference",
      "cpu",
      L("算力服務", "Inference"),
      L("供應者實收", "Operator net"),
    ],
    ["data", "data", L("資料貢獻", "Data"), L("委託實收", "Contributor net")],
  ];
  const ident = async (id) => {
    const [s, p] = await Promise.all([api("status"), api("borg/identity")]);
    if (!current(id)) return;
    const ok = s.chainId === p.chainId && s.genesis === p.genesis;
    const label = {
      mainnet: L("主網", "Mainnet"),
      testnet: L("測試網", "Testnet"),
      rehearsal: L("演練網", "Rehearsal"),
    }[p.name];
    const n = $("net");
    n.textContent = ok && label ? label : L("未知網路", "Unknown");
    n.classList.toggle("pinned", Boolean(ok && label));
    n.title = `Chain ID  ${s.chainId}\nGenesis  ${s.genesis}`;
    $("foot").innerHTML =
      `<span>BorgChain Explorer &nbsp; / &nbsp; ${esc(n.textContent)} · Chain ${num(s.chainId)}</span><span>Genesis &nbsp; ${mono("/block/0", s.genesis)} &nbsp; · &nbsp; v2</span>`;
  };
  EXT.prepare = (page) => {
    const id = ++serial;
    document.body.classList.add("vx");
    document.body.classList.toggle("home", page === "");
    const group =
      page === "block"
        ? "blocks"
        : ["tx", "txs", "address"].includes(page)
          ? "transactions"
          : ["cert", "records"].includes(page)
            ? "verify"
            : page === "rewards"
              ? "income"
              : pages.some(([p]) => p === page)
                ? page
                : "ecosystem";
    const links = document.querySelector("nav.links");
    links.setAttribute("aria-label", L("主導覽", "Main"));
    links.innerHTML = pages
      .map(
        ([p, i, z, e]) =>
          `<a href="/${p}" ${group === p ? 'aria-current="page" class="on"' : ""}>${icon(i, 17)}<span>${L(z, e)}</span></a>`,
      )
      .join("");
    document.querySelector(".brand").innerHTML =
      '<img class="logo-night" width="150" height="33" src="/assets/logo.png" alt="BorgChain"><img class="logo-day" width="150" height="33" src="/assets/logo-light.svg" alt="BorgChain">';
    if (!$("net"))
      document
        .querySelector(".tools")
        .insertAdjacentHTML("afterbegin", '<a href="/network" id="net"></a>');
    $("net").textContent = L("載入中", "Loading");
    $("net").classList.remove("pinned");
    $("net").removeAttribute("title");
    $("foot").replaceChildren();
    $("theme").ariaLabel = L("切換深淺色", "Change theme");
    $("lang").ariaLabel = L("切換語言", "Change language");
    $("q").setAttribute("aria-label", L("搜尋全鏈", "Search the chain"));
    $("q").setAttribute("aria-keyshortcuts", "/");
    document.title = `${pages.find(([p]) => p === group).slice(2)[lang === "zh" ? 0 : 1]} · BorgChain Explorer`;
    ident(id).catch(() => {
      if (current(id)) $("net").textContent = L("離線", "Offline");
    });
  };
  document.addEventListener("keydown", (e) => {
    if (e.isComposing || e.defaultPrevented) return;
    if (e.key === "Escape" && e.target.matches("#hq, #q")) {
      e.preventDefault();
      if (e.target.value) e.target.value = "";
      else e.target.blur();
      return;
    }
    if (
      e.key !== "/" ||
      e.altKey ||
      e.metaKey ||
      e.ctrlKey ||
      e.target.matches("input,textarea,select,[contenteditable]")
    )
      return;
    e.preventDefault();
    ($("hq") || $("q")).focus();
  });
  const coverage = (d) =>
    !d
      ? note(L("索引未啟用或尚未就緒。", "Index unavailable or not ready."))
      : `<div class="vx-coverage">${L("索引高度", "Indexed")} ${num(d.indexed)} / ${num(d.head)} · ${L("查詢快照", "Snapshot")} #${num(d.at)} ${d.hasGaps ? L(" · 歷史有缺口，連續資料自區塊 ", " · Incomplete history, continuous from block ") + num(d.from) : ""}
    ${!d.synced ? L(" · 同步中", " · Syncing") : ""}</div>`;
  const shorten = (v, n = 6) =>
    v == null ? "—" : nanite(v, n).replace(" BOLT", "");
  const sums = (d) => {
    if (!d || d.state !== "settled") return [null, null, null, null];
    const v = (k) =>
      d.missing.includes(k)
        ? null
        : (d.totals[k] ?? (d.bootstrap ? "0" : null));
    return [
      d.amounts && BorgLedger(d.amounts, d.seats, d.history)
        ? d.amounts.paid
        : null,
      v("storage.gross"),
      v("inference.net"),
      v("data.net"),
    ];
  };
  const metric = (i, caption, value, sub, k, url) =>
    `<a class="vx-metric tone-${k}" href="${url}"><span>${icon(i, 17)}${caption}</span><div>${value}</div><small>${sub}</small></a>`;
  function chart(data) {
    const rows = data?.bins || [];
    if (!rows.some((v) => v.count != null))
      return empty(
        L("等待有完整收據的區塊", "Waiting for blocks with receipts"),
      );
    const max = Math.max(1, ...rows.map((v) => v.count || 0)),
      w = 560,
      h = 148;
    const step = w / Math.max(rows.length - 1, 1),
      x = (i) => i * step,
      y = (n) => h - (n * h) / max;
    let paths = "",
      run = [];
    function flush() {
      if (!run.length) return;
      const line = run.map(([i, n]) => x(i) + "," + y(n)).join(" ");
      paths += `<polygon points="${x(run[0][0])},${h} ${line} ${x(run.at(-1)[0])},${h}" fill="url(#area)"/><polyline points="${line}" fill="none" stroke="var(--ink)" stroke-width="2.6" stroke-linejoin="round"/>`;
      run = [];
    }
    rows.forEach(({ count }, i) =>
      count == null ? flush() : run.push([i, count]),
    );
    flush();
    const title = L(
      "每時段交易數，缺值留白",
      "Transactions per interval, gaps are unobserved",
    );
    const time = (t) =>
      new Date(t * 1000)
        .toISOString()
        .slice(data.hours === 24 ? 11 : 5, data.hours === 24 ? 16 : 10);
    return `<div class="vx-figure"><b>${num(data.total)}</b><small>${data.partial ? L("部分時段有資料", "Partial window") : L("筆交易", "transactions")}</small></div>
      <svg class="vx-chart" viewBox="-55 -13 625 194" role="img" aria-label="${title}"><defs><linearGradient id="area" x1="0" x2="0" y2="1"><stop stop-color="#439aff" stop-opacity=".37"/><stop offset="1" stop-color="#439aff" stop-opacity=".04"/></linearGradient></defs>
      ${[0, 0.25, 0.5, 0.75, 1].map((v) => `<path d="M0 ${y(v * max)}h560" stroke="var(--line)" stroke-dasharray="5 5"/><text x="-10" y="${y(v * max) + 4}" text-anchor="end">${fmt(max * v, 1)}</text>`).join("")}${paths}
      ${rows.map((r, i) => (r.count == null ? "" : `<circle cx="${x(i)}" cy="${y(r.count)}" r="${i === rows.length - 1 ? 5 : 3}" fill="var(--ink)"><title>${time(r.time)} UTC · ${num(r.count)}</title></circle>`)).join("")}
      ${[0, 0.25, 0.5, 0.75, 1].map((v) => `<text x="${v * w}" y="175" text-anchor="${v === 0 ? "start" : v === 1 ? "end" : "middle"}">${time(rows[Math.round(v * (rows.length - 1))].time)}</text>`).join("")}</svg>`;
  }
  async function home(_, q) {
    const id = serial;
    const hours = [24, 168, 720].includes(+q.get("hours"))
      ? +q.get("hours")
      : 168;
    const [s, b, t, d, activity, nodes] = await Promise.all([
      api("status"),
      api("blocks?limit=5"),
      safe(api("borg/transactions?size=10")),
      safe(api("borg/income")),
      safe(api("borg/activity?hours=" + hours)),
      safe(nodesCensus()),
    ]);
    if (!current(id)) return;
    const accounted = sums(d),
      height = s.head.number;
    const observed = nodes?.enabled ? num(nodes.total) : "—";
    $app.innerHTML = `<section class="vx-hero"><img src="/assets/network.webp" alt="" fetchpriority="high"><div class="wrap">
      <div class="vx-kicker">BORGCHAIN &nbsp; / &nbsp; ${esc(s.stage.toUpperCase())} &nbsp; · &nbsp; CHAIN ${s.chainId}</div>
      <h1>BorgChain <span>${L("區塊瀏覽器", "Explorer")}</span></h1>
      <form id="hs">${icon("search", 22)}<input autocomplete="off" spellcheck="false" id="hq" aria-keyshortcuts="/" aria-label="${tSearch()}" placeholder="${tSearch()}"><kbd>/</kbd>
      <button>${icon("arrow")}${L("搜尋", "Search")}</button></form>
      <div class="vx-quick">${L("快速查詢", "Explore")} <a href="/block/${height}">#${num(height)}</a><a href="/network">${L("全球節點", "Global nodes")}</a><a href="/network?tab=compute">1 BOLT ${L("算力", "compute")}</a></div>
    </div></section>
    <section class="vx-panel vx-metrics">
      ${metric("block", L("最新區塊", "Latest block"), unit(num(height), ""), L("已確定至 #", "Finalized #") + num(s.finalized), 0, "/block/" + height)}
      ${metric("time", L("平均出塊時間", "Block time"), unit(s.blockTime ? fmt(s.blockTime) : "—", L("秒", "s")), L("最近最多 60 個區塊", "Up to 60 recent blocks"), 1, "/blocks")}
      ${metric("tx", L("每秒交易數", "Throughput"), unit(fmt(activity?.tps), "TPS"), L("最近 60 秒", "Last 60 seconds"), 2, "/transactions")}
      ${metric("world", L("全球可見節點", "Visible nodes"), unit(observed, ""), L("分布與算力估值 →", "Locations & compute →"), 3, "/network")}
    </section>
    <div class="vx-grid">
      <section class="vx-panel vx-pad"> <div class="vx-head"><h2>${L("交易趨勢", "Transactions")}</h2><div class="vx-segment">${[24, 168, 720].map((v, i) => `<a class="${hours === v ? "on" : ""}" href="/?hours=${v}">${["24H", "7D", "30D"][i]}</a>`).join("")}</div></div>
        ${chart(activity)}<small>UTC · ${L("缺少資料的時段保留空白", "Missing intervals are left blank")}</small></section>
      <section class="vx-panel vx-pad">${head(L("四類收益", "Income by source"), "/income", L("查看明細", "Details"))}
        <div class="vx-line"><small>${d?.state === "settled" ? L("已結算期 #", "Settled epoch #") + num(d.epoch) : L("等待完整的結算資料", "Waiting for settlement data")}</small><small>BOLT</small></div>
        ${choices()
          .map(
            ([k, i, label, hint], n) =>
              `<a class="vx-income" href="/income?kind=${k}">${symbol(i, n)}<span><b>${label}</b><small>${hint}</small></span><strong title="${amount(accounted[n])}">${shorten(accounted[n])}</strong>›</a>`,
          )
          .join("")}</section>
      <section class="vx-panel">${head(L("最新區塊", "Latest blocks"), "/blocks")}
        ${b.blocks.map((x) => `<div class="vx-item">${symbol("block")}<span>${bLink(x.number)}<small>${ago(x.timestamp)}</small></span><span>${addr(x.miner)}<small>${x.txs < 0 ? "—" : num(x.txs)} ${L("筆交易", "txs")}</small></span>${final(x.number <= s.finalized)}</div>`).join("")}</section>
      <section class="vx-panel">${head(L("最新交易", "Latest transactions"), "/transactions")}
        ${
          t?.txs
            .slice(0, 5)
            .map(
              (x) =>
                `<div class="vx-item">${symbol("tx", 1)}<span>${mono("/tx/" + x.hash, x.hash)}<small>${ago(x.timestamp)}</small></span><span>${esc(x.method)}<small>#${num(x.block)}</small></span><span class="r" title="${amount(x.value)}">${shorten(x.value)}<small>BOLT</small></span></div>`,
            )
            .join("") ||
          empty(
            t
              ? L("這個範圍內尚無交易", "No transactions in this range")
              : L("交易索引尚未就緒", "Index unavailable"),
          )
        }</section>
    </div>`;
    $("hs").onsubmit = (e) => {
      e.preventDefault();
      doSearch($("hq"));
    };
    every(15000, async () => {
      if (
        current(id) &&
        !$("hq")?.value &&
        !$app.contains(document.activeElement)
      )
        await home(_, q);
    });
  }
  const tSearch = () =>
    L(
      "搜尋區塊、交易、地址、節點或證書編號",
      "Search blocks, transactions, addresses, nodes or certificate codes",
    );

  const urlFor = (path, q) => path + (q.size ? "?" + q : "");
  const opt = (s, name, current) =>
    `<option value="${esc(s)}" ${s === current ? "selected" : ""}>${esc(name)}</option>`;
  const pager = (d, params) => {
    const href = (n) => {
      const q = new URLSearchParams(params);
      q.set("page", n);
      return esc(urlFor(location.pathname, q));
    };
    const link = (n, name, enabled) =>
      enabled
        ? `<a class="vx-btn" href="${href(n)}">${name}</a>`
        : `<button class="vx-btn" disabled>${name}</button>`;
    return `<form class="vx-pager" id="vx-jump"><small>${num(d.total ?? d.count)} ${L("筆", "results")}</small>
      ${link(d.page - 1, "‹ " + L("上頁", "Prev"), d.page > 1)}
      <label>${L("頁", "Page")} <input name="page" type="number" inputmode="numeric" min="1" max="${d.pages}" required value="${d.page}"> / ${num(d.pages)}</label>
      <button class="vx-btn">${L("前往", "Go")}</button>${link(d.page + 1, L("下頁", "Next") + " ›", d.page < d.pages)}</form>`;
  };
  function bindPager(params) {
    if (!$("vx-jump")) return;
    $("vx-jump").onsubmit = (e) => {
      e.preventDefault();
      const p = new URLSearchParams(params);
      p.set("page", e.target.elements.page.value);
      nav(urlFor(location.pathname, p));
    };
  }
  async function transactions(scope = {}, legacy = null) {
    const id = serial,
      p = new URLSearchParams(location.search);
    const q = new URLSearchParams();
    for (const k of [
      "status",
      "method",
      "direction",
      "q",
      "page",
      "size",
      "at",
      "anchor",
    ]) {
      if (p.has(k) && (k !== "direction" || scope.address)) q.set(k, p.get(k));
    }
    const request = new URLSearchParams(q);
    if (scope.block != null) request.set("block", scope.block);
    if (scope.address) request.set("address", scope.address);
    const container = document.createElement("section");
    container.className = "vx-panel vx-ledger";
    if (legacy) legacy.before(container);
    else $app.append(container);
    container.innerHTML = empty(t("loading"));
    let d;
    try {
      d = await api("borg/transactions?" + request);
      if (
        scope.hash &&
        (d.blockHash !== scope.hash ||
          d.txs.some((x) => x.blockHash !== scope.hash))
      )
        throw new Error(L("區塊雜湊已改變", "Block hash changed"));
    } catch (e) {
      if (current(id))
        container.innerHTML =
          note(
            L(
              "無法使用全量查詢，請重載最新快照。",
              "Full-history search unavailable. Reload the snapshot.",
            ),
          ) +
          `<div class="vx-pad"><small>${esc(e.message)}</small><a href="${esc(location.pathname)}">${L("重設查詢", "Reset query")}</a></div>`;
      return;
    }
    if (!current(id)) return;
    if (legacy) {
      if (scope.address) {
        const details = document.createElement("details");
        details.className = "vx-legacy";
        details.innerHTML = `<summary>${L("其他關聯紀錄（含代幣事件與合約呼叫）", "Additional activity including token and contract events")}</summary>`;
        legacy.before(details);
        details.append(legacy);
      } else legacy.remove();
    }
    const c = d.coverage;
    q.set("at", c.at);
    q.set("anchor", c.anchor);
    if (!p.has("at"))
      history.replaceState(null, "", urlFor(location.pathname, q));
    const filter = (name, title, values) =>
      `<label>${title}<select name="${name}">${values.map(([k, v]) => opt(k, v, name === "size" ? String(d.size) : q.get(name))).join("")}</select></label>`;
    const dirs = [
      ["", L("全部方向", "All directions")],
      ["sent", L("發送", "Sent")],
      ["received", L("接收", "Received")],
      ["self", L("自轉帳", "Self")],
    ];
    const rows = d.txs
      .map((x) => {
        const dir = scope.address
          ? x.from === x.to
            ? dirs[3][1]
            : x.from.toLowerCase() === scope.address.toLowerCase()
              ? dirs[1][1]
              : dirs[2][1]
          : "";
        return `<tr><td>${x.index}</td><td>${mono("/tx/" + x.hash, x.hash)}<small>${ago(x.timestamp)}</small></td>
        <td>${bLink(x.block)}<small>${final(x.block <= c.finalized)}</small></td>
        <td><span class="badge">${esc(x.method)}</span></td>
        <td>${addr(x.from)}<small>→ ${addr(x.to)}</small></td>
        ${dir ? `<td>${dir}</td>` : ""}<td>${stamp(x.success, L("成功", "Success"), L("失敗", "Failed")).replace(x.success ? "good" : "wait", x.success ? "good" : "failed")}</td>
        <td class="r mono" title="${amount(x.value)}">${amount(x.value)}<small>${amount(x.fee)}</small></td></tr>`;
      })
      .join("");
    container.innerHTML = `<div class="vx-head"><h2>${L("交易明細", "Transactions")} <small>${num(d.total)}</small></h2>
      <a href="${esc(location.pathname)}">${L("重設並更新", "Reset & refresh")}</a></div>
      ${coverage(c)}
      <form class="vx-filter" id="vx-filter">
      <label>${L("關鍵字", "Keyword")}<input name="q" maxlength="128" value="${esc(q.get("q"))}" placeholder="${L("地址、雜湊、方法、區塊或序號", "Address, hash, method, block or index")}"></label>
      ${filter("method", L("方法", "Method"), [["", L("全部方法", "All methods")], ...[...new Set([...d.methods, ...(q.get("method") ? [q.get("method")] : [])])].map((m) => [m, m])])}
      ${filter("status", L("結果", "Status"), [
        ["", L("全部", "All")],
        ["success", L("成功", "Success")],
        ["failed", L("失敗", "Failed")],
      ])}
      ${scope.address ? filter("direction", L("方向", "Direction"), dirs) : ""}${filter(
        "size",
        L("每頁", "Page size"),
        [10, 25, 50].map((v) => [String(v), v]),
      )}
      <button class="vx-btn primary">${icon("search", 16)}${L("篩選", "Filter")}</button></form>
      ${
        d.blockComplete === false
          ? note(
              L(
                "區塊內容或收據不完整，無法確認交易總數。",
                "Block body or receipts unavailable.",
              ),
            )
          : rows
            ? `<div class="scroll" tabindex="0"><table class="tbl vx-table">
      <thead><tr><th>#</th><th>${L("交易雜湊", "Transaction hash")}</th><th>${L("區塊與最終性", "Block & finality")}</th><th>${L("方法", "Method")}</th><th>${L("發送 → 接收", "From → To")}</th>
      ${scope.address ? `<th>${L("方向", "Direction")}</th>` : ""}<th>${L("執行", "Execution")}</th><th class="r">${L("金額 / 手續費", "Value / Fee")} · BOLT</th></tr></thead><tbody>${rows}</tbody></table></div>`
            : empty(
                L(
                  "目前範圍沒有符合條件的交易",
                  "No matches in the covered range",
                ),
              )
      }
      ${pager(d, q)}`;
    const form = $("vx-filter");
    form.onsubmit = (e) => {
      e.preventDefault();
      const params = new URLSearchParams({ at: c.at, anchor: c.anchor });
      for (const [k, v] of new FormData(form)) if (v) params.set(k, v.trim());
      nav(urlFor(location.pathname, params));
    };
    form.onchange = (e) => {
      if (e.target.tagName === "SELECT") form.requestSubmit();
    };
    bindPager(q);
  }
  EXT.transactions = transactions;
  EXT.pages.transactions = EXT.pages.txs = async () => {
    $app.innerHTML = `<h1>${icon("tx", 24)} ${L("全鏈交易", "Transactions")}</h1>`;
    await transactions();
  };
  EXT.pages[""] = home;
  EXT.pages.ecosystem = async () => {
    const list = [
      [
        "/network",
        "world",
        "全球節點與算力",
        "Nodes & compute",
        "查看節點國別、已交付的吞吐量和 1 BOLT 的服務量",
        "Locations, settled throughput and purchasing power",
      ],
      [
        "/validators",
        "seal",
        "驗證者",
        "Validators",
        "委員會、質押與投票",
        "Committee, stake and votes",
      ],
      [
        "/borg",
        "ecosystem",
        "Borg 協定",
        "Borg protocol",
        "持有者、Drone 與近期事件",
        "Owners, drones and events",
      ],
      [
        "/borg/locutus",
        "cpu",
        "Locutus",
        "Locutus",
        "推論模型、報價與通道",
        "Models, prices and channels",
      ],
      [
        "/compute",
        "cpu",
        "推論市場",
        "Inference market",
        "查詢工作與供應者",
        "Jobs and providers",
      ],
      [
        "/tee",
        "seal",
        "可信執行環境",
        "Trusted execution",
        "機器、租用和證明",
        "Machines, leases and attestations",
      ],
      [
        "/borg/commissions",
        "data",
        "委託",
        "Commissions",
        "報酬、交付與驗收",
        "Rewards, delivery and approval",
      ],
      [
        "/borg/cases",
        "seal",
        "陪審（Juror）",
        "Jurors",
        "審理案件與裁決",
        "Cases and rulings",
      ],
      [
        "/borg/vinculum",
        "storage",
        "Vinculum",
        "Vinculum",
        "資料庫與貢獻紀錄",
        "Repositories and contributions",
      ],
      [
        "/borg/directives",
        "data",
        "指令",
        "Directives",
        "平台與持有者指令",
        "Platform and Owner directives",
      ],
    ];
    $app.innerHTML = `<h1>${L("生態系", "Ecosystem")}</h1><div class="vx-directory">${list
      .map(
        ([url, i, z, e, d, f], n) =>
          `<a class="vx-panel vx-pad" href="${url}">${symbol(i, n % 4)}<h2>${L(z, e)}</h2><p>${L(d, f)}</p>${icon("arrow")}</a>`,
      )
      .join("")}</div>`;
  };

  const grid = (items) =>
    `<div class="vx-griddata">${items.map(([k, v]) => `<div><small>${k}</small><strong>${v}</strong></div>`).join("")}</div>`;
  EXT.pages.income = EXT.pages.rewards = async (_, q) => {
    const id = serial,
      which = choices().findIndex(([k]) => k === q.get("kind")),
      index = which < 0 ? 0 : which;
    const [k, ic, label, hint] = choices()[index];
    const params = new URLSearchParams({ kind: k });
    if (q.has("epoch")) params.set("epoch", q.get("epoch"));
    if (q.has("page")) params.set("page", q.get("page"));
    const request = new URLSearchParams(params);
    if (!index) request.delete("kind");
    const d = await safe(api("borg/income?" + request));
    if (!current(id)) return;
    const base = `<h1>${icon("income", 25)}${L("四類收益", "Income by source")}</h1>`;
    const tabs = `<div class="vx-tabs">${choices()
      .map(
        ([key, i, z], n) =>
          `<a class="tone-${n} ${n === index ? "on" : ""}" href="/income?kind=${key}${d?.epoch != null ? "&epoch=" + d.epoch : ""}">${icon(i)}${z}</a>`,
      )
      .join("")}</div>`;
    const refs = [
      "/validators",
      "/borg/economy",
      "/borg/locutus",
      "/borg/commissions",
    ];
    const concept = [
      L(
        "發行基數只含已放款的再生費部分。手續費另列。",
        "Only the released regeneration component backs issuance. Tips are separate.",
      ),
      L(
        "買方預付後按副本履約結算。保證金、未服務金額與退款另列。",
        "Rent is settled per served copy. Bond, unserved amounts and refunds are separate.",
      ),
      L(
        "只計新增兌付額，扣除訓練池提列。AIHub 外部帳單另計。",
        "New voucher redemptions less the training allocation. External AIHub invoices are excluded.",
      ),
      L(
        "資料委託按驗收和仲裁結果結算。模型分潤尚未開放。",
        "Data is paid upon acceptance or arbitration. Model revenue sharing is unavailable.",
      ),
    ][index];
    const heading = `<section class="vx-panel vx-pad">${head(label, refs[index], L("相關紀錄", "Related records"))}<p class="vx-muted">${concept}</p>`;
    if (!d || !["partial", "settled"].includes(d.state)) {
      $app.innerHTML =
        base +
        tabs +
        heading +
        empty(
          d?.state === "unsettled"
            ? L("尚無已結算期", "No settled epoch yet")
            : L(
                "缺少完整的已確定資料，請確認期別或索引進度。",
                "Check the epoch or wait for finalized data.",
              ),
        ) +
        coverage(d?.coverage) +
        "</section>";
      return;
    }
    params.set("epoch", d.epoch);
    const metrics = d.amounts,
      totals = d.totals;
    const v = (key) =>
      amount(
        d.missing.includes(key)
          ? null
          : (totals[key] ?? (d.bootstrap ? 0 : null)),
      );
    const chooser = `<form class="vx-epoch" id="choose-epoch"><label>${L("結算期", "Epoch")} <input type="number" required min="0" max="${d.latest}" name="epoch" value="${d.epoch}"></label>
      <button class="vx-btn">${L("查詢", "View")}</button><a href="/income?kind=${k}">${L("最新一期", "Latest")}</a>
      <small>${bLink(d.start)} – ${bLink(d.end)}</small></form>`;
    const details = [
      [
        [L("放款基數", "Released base"), amount(metrics?.regen)],
        [L("驗證預算 5%", "Budget 5%"), amount(metrics?.budget)],
        [L("超額轉訓練池", "Excess to training"), amount(metrics?.excess)],
        [L("未發行", "Unissued"), amount(metrics?.unissued)],
        [L("取整餘額", "Rounding"), amount(metrics?.rounding)],
        [L("優先手續費", "Priority fees"), amount(metrics?.tips)],
      ],
      [
        [L("可提領", "Claimable"), v("storage.net")],
        [L("保證金", "Bond"), v("storage.bond")],
        [L("退款", "Refunds"), v("storageRefund.refund")],
        [L("未服務", "Unserved"), v("dropped.unserved")],
        [L("公共歷史贊助", "History prepayment"), amount(metrics?.sponsored)],
        [L("上期轉入", "Carried in"), amount(metrics?.carried)],
        [L("歷史抽查應付", "History payable"), amount(metrics?.historyPaid)],
        [L("轉入下期", "Carried forward"), amount(metrics?.carryOut)],
      ],
      [
        [L("新增兌付", "Gross redeemed"), v("inference.gross")],
        ["Collective", v("inference.collective")],
        [L("訓練池", "Training pool"), v("inference.training")],
      ],
      [
        [L("委託毛額", "Gross award"), v("data.gross")],
        [L("協定費", "Protocol fee"), v("data.fee")],
        [L("託管分成", "Host share"), v("data.hostPaid")],
        [L("退款", "Refunds"), v("dataRefund.refund")],
        [
          L("買方仲裁費", "Client arbitration fee"),
          v("arbitration.clientPaid"),
        ],
        [
          L("供應者仲裁費", "Provider arbitration fee"),
          v("arbitration.providerPaid"),
        ],
        [L("陪審實收", "Juror payments"), v("arbitration.jurorsPaid")],
        [
          L("仲裁尾數銷毀", "Arbitration rounding burn"),
          v("arbitration.burned"),
        ],
      ],
    ];
    const seats = metrics
      ? `<section class="vx-panel vx-pad">${head(L("當期工作證據", "Committee evidence"), "/block/" + d.settlement, L("結算區塊", "Settlement block"))}
      <div class="scroll"><table class="tbl"><thead><tr>${[L("收款地址", "Recipient"), L("席位權重", "Weight"), L("有效提案", "Proposals"), L("有效投票", "Votes"), L("手續費", "Tips"), "BOLT"].map((v) => `<th>${v}</th>`).join("")}</tr></thead>
      <tbody>${d.seats.map((m) => `<tr><td>${addr(m.recipient)} ${m.eligible ? "" : L("不具資格", "Ineligible")}</td><td>${m.weight}</td><td>${num(m.proposals)}</td><td>${num(m.votes)}</td><td>${amount(m.tips)}</td><td>${amount(m.paid)}</td></tr>`).join("")}</tbody></table></div>
      <small>${L("提案／投票權重", "Proposal / vote split")} ${metrics.proposalBps / 100}% / ${100 - metrics.proposalBps / 100}%</small>
      ${note(BorgLedger(metrics, d.seats, d.history) ? L("逐席實收、未發額、優先手續費、供給與歷史贊助均已重算相符。", "Awards, unissued amounts, tips, supply and history funding reconcile.") : L("對帳未通過，暫停顯示驗證收益合計。", "Reconciliation failed. The validator total is hidden."))}
      <h2>${L("當期供給對帳", "Supply reconciliation")}</h2>${grid(["opening", "minted", "burned", "closing"].map((f, n) => [[L("期初", "Opening"), L("鑄造", "Minted"), L("銷毀", "Burned"), L("期末", "Closing")][n], amount(metrics[f])]))}
      ${grid(["feeBurn", "penalties", "protocolBurn", "otherBurn"].map((f, n) => [[L("基礎手續費銷毀", "Base fee burn"), L("扣罰", "Penalties"), L("協定銷毀", "Protocol burn"), L("其他銷毀", "Other burn")][n], amount(metrics[f])]))}
      ${note(L("期末減期初，扣除鑄造並加回銷毀，差額為 ", "Closing minus opening, less issuance plus burns, residual ") + (BigInt(metrics.closing) - BigInt(metrics.opening) - BigInt(metrics.minted) + BigInt(metrics.burned)) + " wei")}
      </section>`
      : "";
    const rows = d.records
      .map((r) => {
        const x = r.data;
        return `<tr><td>${mono("/tx/" + r.tx, r.tx)}<small>${bLink(r.block)} · log ${r.log}</small></td><td>${esc(r.kind)} #${esc(r.id)}</td>
        <td>${x.operator || x.provider || x.client || x.sponsor ? addr(x.operator || x.provider || x.client || x.sponsor) : x.providerId ? "#" + x.providerId : "—"}</td>
        <td class="r">${amount(x.gross ?? x.refund ?? x.prepaid ?? x.unserved ?? x.jurorsPaid)}</td><td class="r">${amount(x.net)}</td>
        <td><details><summary>${L("證據", "Evidence")}</summary><pre>${esc(JSON.stringify({ ...x, blockHash: r.blockHash }, null, 2))}</pre></details></td></tr>`;
      })
      .join("");
    const events = `<section class="vx-panel">${head(L("資金紀錄", "Settlement records"))}${
      rows
        ? `<div class="scroll"><table class="tbl"><thead><tr>${[L("交易與事件", "Transaction"), L("來源", "Source"), L("參與者", "Participant"), L("金額", "Amount"), L("實收", "Net"), "wei"].map((v) => `<th>${v}</th>`).join("")}</tr></thead>
      <tbody>${rows}</tbody></table></div>`
        : empty(
            L(
              "本期沒有可核對的明細",
              "No attributable receipts for this epoch",
            ),
          )
    }${pager(d, params)}</section>`;
    $app.innerHTML =
      base +
      tabs +
      chooser +
      heading +
      `<div class="vx-figure">${symbol(ic, index)} <b>${amount(sums(d)[index])}</b> <small>BOLT · ${hint}</small></div>` +
      (d.state === "partial"
        ? note(
            L(
              "索引有缺口，不提供整期合計。",
              "Index has gaps. No whole-epoch totals.",
            ),
          )
        : grid(details[index])) +
      (!d.bootstrap
        ? note(
            L(
              "舊版鏈未記錄的分帳欄位以「—」表示。",
              "A dash marks amounts without legacy allocation evidence.",
            ),
          )
        : "") +
      (index === 1 && d.history.length
        ? note(
            L(
              "通過歷史抽查的供應者編號（每次通過一份）",
              "History passes by provider ID",
            ) +
              " " +
              d.history.join(", "),
          )
        : "") +
      coverage(d.coverage) +
      "</section>" +
      (index ? events : seats);
    $("choose-epoch").onsubmit = (e) => {
      e.preventDefault();
      nav(
        "/income?kind=" + k + "&epoch=" + Number(e.target.elements.epoch.value),
      );
    };
    if (index) bindPager(params);
  };

  EXT.pages.network = async (_, q) => {
    const id = serial;
    const compute = q.get("tab") === "compute";
    const opts = { L, q, nav, refresh: route, sample: false };
    const data = compute
      ? await safe(
          api(
            "borg/capacity?" +
              new URLSearchParams({
                input: q.get("input") || "1000",
                cached: q.get("cached") || "0",
                output: q.get("output") || "250",
                seconds: q.get("seconds") || "86400",
              }),
          ),
        )
      : await safe(nodesCensus());
    if (!current(id)) return;
    $app.innerHTML = '<div id="bn-root"></div>';
    if (compute) BorgNetwork.compute($("bn-root"), data, opts);
    else {
      const update = BorgNetwork.map($("bn-root"), data, opts);
      if (update)
        every(30000, async () => {
          nodesCache = null;
          const fresh = await safe(nodesCensus());
          if (current(id)) update(fresh);
        });
    }
  };
  EXT.v2 = {
    icon,
    head,
    symbol,
    empty,
    note,
    coverage,
    current,
    get serial() {
      return serial;
    },
  };
})();
