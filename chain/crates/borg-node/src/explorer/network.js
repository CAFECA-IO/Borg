// Info: (20261220 - Luphia) Shared renderer. Only the separate design preview supplies sample data.
window.BorgNetwork = (() => {
  "use strict";
  const esc = (x) =>
    String(x ?? "").replace(
      /[&<>"']/g,
      (c) =>
        ({
          "&": "&amp;",
          "<": "&lt;",
          ">": "&gt;",
          '"': "&quot;",
          "'": "&#39;",
        })[c],
    );
  const fmt = (n, precision = 3) =>
    n == null
      ? "—"
      : (typeof n === "string" && /^\d+$/.test(n)
          ? BigInt(n)
          : Number(n)
        ).toLocaleString("en-US", { maximumFractionDigits: precision });
  const bolt = (n) =>
    n == null
      ? "—"
      : (BigInt(n) / 1000000n).toLocaleString("en-US") +
        ("." + String(BigInt(n) % 1000000n).padStart(6, "0"))
          .replace(/0+$/, "")
          .replace(/^\.$/, "");
  const short = (s) => (s ? esc(s.slice(0, 9) + "…" + s.slice(-6)) : "—");
  const utc = (ts) =>
    new Date(ts * 1000).toISOString().slice(0, 19).replace("T", " ");
  const metric = (k, v, n) =>
    `<div><span>${k}</span><strong>${v}</strong><small>${n}</small></div>`;
  const table = (headers, body) =>
    `<div class="bn-scroll" tabindex="0"><table><thead><tr>${headers.map((s) => `<th>${s}</th>`).join("")}</tr></thead><tbody>${body}</tbody></table></div>`;
  const notice = (s) => `<p class="bn-note" role="status">${s}</p>`;
  const wrap = (box, opts) => {
    const { L, compute, sample } = opts;
    box.classList.add("bn");
    box.innerHTML = `<div class="bn-head"><h1>${L("全球節點與算力", "Global network")}</h1>
  <div class="bn-tabs"><a href="${sample ? "#" : ""}/network" ${compute ? "" : 'aria-current="page"'}>${L("節點分布", "Node map")}</a><a href="${sample ? "#" : ""}/network?tab=compute" ${compute ? 'aria-current="page"' : ""}>${L("全網算力與 1 BOLT", "Compute & 1 BOLT")}</a></div></div>
  ${sample ? notice(L("互動設計稿 · 節點、實測值與報價均為模擬資料", "Design preview · Node counts, measurements and quotes are examples")) : ""}
  <div class="bn-content" aria-live="polite"></div>`;
    return box.querySelector(".bn-content");
  };

  function map(box, d, opts) {
    const { L, refresh } = opts,
      el = wrap(box, { ...opts, compute: false });
    if (!d?.enabled) {
      el.innerHTML =
        notice(
          d
            ? L(
                "這個節點未連上 P2P 網路，無法統計節點分布。",
                "This node is not connected to the P2P network.",
              )
            : L("節點資料暫時無法讀取。", "The node census is unavailable."),
        ) +
        '<button class="bn-btn">' +
        L("重試", "Retry") +
        "</button>";
      el.querySelector("button").onclick = refresh;
      return;
    }
    const en = L(false, true);
    const regions = new Intl.DisplayNames([en ? "en" : "zh-TW"], {
      type: "region",
    });
    const title = (code) =>
      !code
        ? L("未定位", "Unknown")
        : !en && code === "TW"
          ? "臺灣"
          : regions.of(code) || code;
    const clean = (cc) =>
      typeof cc === "string" && /^[A-Z]{2}$/.test(cc) ? cc : "";
    let selected = null,
      page = 0,
      v = "",
      filter = "",
      kind = "",
      paused = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const $ = (s) => el.querySelector(s);
    el.innerHTML = `<section class="bn-metrics bn-panel"></section>
  <div class="bn-grid"><section class="bn-panel bn-world"><div class="bn-top"><b>${L("節點分布", "Node locations")}</b><button class="bn-btn" id="bn-spin"></button></div>
    <canvas id="globe" aria-label="${L("依國家與地區統計的地球儀，可從清單選取地區", "Node globe by region. Select a region in the list.")}"></canvas>
    <small>${L("拖曳旋轉，從清單選擇地區可定位並篩選節點", "Drag to rotate. Choose a region to focus and filter.")}</small></section>
    <section class="bn-panel bn-pad bn-places"><div class="bn-top"><h2>${L("國家與地區", "Countries & regions")}</h2><button class="bn-link" id="bn-all">${L("全部", "All")}</button></div>
    <input type="search" id="bn-region" placeholder="${L("搜尋地區或國家碼", "Search region or code")}" aria-label="${L("搜尋地區", "Search regions")}">
    <div class="bn-countries" id="nw-cc"></div></section></div>
  <section class="bn-panel bn-pad"><div class="bn-top"><h2 id="bn-result"></h2><button id="bn-clear" class="bn-link">${L("清除篩選", "Clear filters")}</button></div>
    <div class="bn-filter"><input type="search" id="bn-peer" placeholder="Peer ID" aria-label="Peer ID">
    <select id="bn-version" aria-label="${L("軟體版本", "Software version")}"></select>
    <select id="bn-kind" aria-label="${L("連線方式", "Connection")}"><option value="">${L("所有連線", "Any connection")}</option>
    <option value="direct">${L("直連", "Direct")}</option><option value="heartbeat">${L("簽名心跳", "Signed heartbeat")}</option>
    <option value="local">${L("本機", "Local")}</option></select></div>
    <div id="nw-list"></div><div class="bn-bottom"><span id="bn-at"></span><div class="bn-filter">
    <button class="bn-btn" id="bn-prev">${L("上一頁", "Previous")}</button><span id="bn-pages"></span><button class="bn-btn" id="bn-next">${L("下一頁", "Next")}</button></div></div></section>
  <p class="bn-foot">${L("包含本機、直連節點與最近 35 分鐘內收到的簽名心跳，依 Peer ID 去重。同一節點的地區依可見公開 IP 推算，位置未經驗證。此處不提供 IP，未定位節點仍列入總數。", "This node, direct peers and signed heartbeats seen within 35 minutes, deduplicated by Peer ID. Regional estimates use observed public IPs and may be inaccurate. No IPs are published. Unknown locations count toward the total.")}
  ${d.geoip ? '<a href="https://db-ip.com" target="_blank" rel="noopener noreferrer">IP Geolocation by DB-IP</a>' : L("未載入地理資料庫。", "No GeoIP database loaded.")}</p>`;
    const globe = makeGlobe($("#globe"));
    const spin = (value) => {
      paused = value;
      globe.pause(value);
      $("#bn-spin").textContent = paused
        ? L("旋轉", "Rotate")
        : L("暫停", "Pause");
    };
    spin(paused);
    $("#bn-spin").onclick = () => spin(!paused);
    const source = (n) =>
      n.local ? "local" : n.direct ? "direct" : "heartbeat";
    const label = (n) =>
      ({
        local: L("本機", "Local"),
        direct: L("直連", "Direct"),
        heartbeat: L("簽名心跳", "Heartbeat"),
      })[source(n)];
    const filtered = () => {
      const rows = d.nodes.filter(
        (n) =>
          (selected === null || clean(n.country) === selected) &&
          (!kind || source(n) === kind) &&
          (!v || n.version === v) &&
          n.peer.includes(filter),
      );
      const pages = Math.max(1, Math.ceil(rows.length / 20));
      page = Math.min(page, pages - 1);
      $("#bn-result").textContent =
        (selected === null ? L("可見節點", "Visible nodes") : title(selected)) +
        " · " +
        fmt(rows.length);
      $("#nw-list").innerHTML = rows.length
        ? table(
            [
              "Peer ID",
              L("國家與地區", "Region"),
              L("版本", "Version"),
              L("來源", "Source"),
              L("最近連線或心跳", "Last seen"),
            ],
            rows
              .slice(page * 20, page * 20 + 20)
              .map(
                (n) =>
                  `<tr><td><button class="bn-link bn-copy" data-peer="${esc(n.peer)}" title="${esc(n.peer)}" aria-label="${L("複製", "Copy")} ${esc(n.peer)}">${short(n.peer)} ⧉</button></td><td>${esc(title(clean(n.country)))}</td><td>${esc(n.version || "—")}</td><td>${label(n)}</td><td>${n.local || n.direct ? L("現在", "Now") : utc(n.seen) + " UTC"}</td></tr>`,
              )
              .join(""),
          )
        : notice(L("沒有符合的節點。", "No nodes match."));
      $("#bn-prev").disabled = page === 0;
      $("#bn-next").disabled = page + 1 === pages;
      $("#bn-pages").textContent = `${page + 1} / ${pages}`;
    };
    const locations = () => {
      const q = $("#bn-region").value.trim().toLowerCase();
      const candidates = d.countries.filter((c) =>
        (title(clean(c.country)) + " " + clean(c.country))
          .toLowerCase()
          .includes(q),
      );
      $("#nw-cc").innerHTML =
        candidates
          .map((c) => {
            const code = clean(c.country),
              p = (c.count * 100) / Math.max(1, d.total);
            return `<button data-code="${code}" aria-pressed="${code === selected}"><span class="bn-code">${code || "—"}</span><span>${esc(title(code))}<i style="width:${p.toFixed(2)}%"></i></span><b>${fmt(c.count)}</b><small>${fmt(p, 1)}%</small></button>`;
          })
          .join("") || notice(L("找不到地區。", "No matching region."));
    };
    function update(fresh) {
      if (!fresh?.enabled) {
        $("#bn-at").textContent = L(
          "無法更新 · 顯示上次資料",
          "Update failed · Last known snapshot",
        );
        return;
      }
      d = fresh;
      const known = d.countries.filter((c) => clean(c.country));
      const total = d.total,
        direct = d.nodes.filter((n) => !n.local && n.direct).length;
      const located = known.reduce((sum, c) => sum + c.count, 0);
      $(".bn-metrics").innerHTML =
        metric(
          L("可見節點", "Visible nodes"),
          fmt(total),
          L("依節點 ID 去重", "Unique peer IDs"),
        ) +
        metric(
          L("國家與地區", "Regions"),
          fmt(known.length),
          L("已定位", "Located") + " " + fmt(located) + " / " + fmt(total),
        ) +
        metric(
          L("直連節點", "Direct peers"),
          fmt(direct),
          L("不含本機", "Excludes this node"),
        ) +
        metric(
          L("僅心跳回報", "Heartbeat only"),
          fmt(d.nodes.filter((n) => source(n) === "heartbeat").length),
          L("最近 35 分鐘", "Past 35 minutes"),
        );
      globe.setMarkers(
        known
          .filter((c) => CENTROIDS[c.country])
          .map((c) => {
            const [lat, lng] = CENTROIDS[c.country];
            return {
              lat,
              lng,
              count: c.count,
              label: title(c.country),
              sub:
                fmt(c.count) +
                " · " +
                fmt((c.count * 100) / Math.max(1, total), 1) +
                "%",
            };
          }),
      );
      $("#bn-version").innerHTML =
        '<option value="">' +
        L("所有版本", "All versions") +
        "</option>" +
        d.versions
          .filter((n) => n.version)
          .map(
            (n) =>
              `<option value="${esc(n.version)}">${esc(n.version)} · ${fmt(n.count)}</option>`,
          )
          .join("");
      $("#bn-version").value = v;
      v = $("#bn-version").value;
      $("#bn-at").textContent = opts.sample
        ? L("模擬快照", "Sample snapshot")
        : L("更新時間 ", "Updated ") + utc(Date.now() / 1000) + " UTC";
      locations();
      filtered();
    }
    $("#bn-prev").onclick = () => {
      page--;
      filtered();
    };
    $("#bn-next").onclick = () => {
      page++;
      filtered();
    };
    $("#bn-version").onchange = (e) => {
      v = e.target.value;
      page = 0;
      filtered();
    };
    $("#bn-kind").onchange = (e) => {
      kind = e.target.value;
      page = 0;
      filtered();
    };
    $("#bn-peer").oninput = (e) => {
      filter = e.target.value.trim();
      page = 0;
      filtered();
    };
    $("#bn-region").oninput = locations;
    $("#bn-all").onclick = () => {
      selected = null;
      page = 0;
      $("#bn-region").value = "";
      locations();
      filtered();
    };
    $("#bn-clear").onclick = () => {
      filter =
        kind =
        v =
        $("#bn-kind").value =
        $("#bn-peer").value =
        $("#bn-version").value =
          "";
      $("#bn-all").click();
    };
    $("#nw-list").onclick = async (e) => {
      const b = e.target.closest("[data-peer]");
      if (!b) return;
      try {
        await navigator.clipboard.writeText(b.dataset.peer);
        b.textContent = L("已複製", "Copied");
      } catch {
        b.textContent = b.dataset.peer;
      }
    };
    $("#nw-cc").onclick = (e) => {
      const button = e.target.closest("[data-code]");
      if (!button) return;
      selected = button.dataset.code;
      const coord = CENTROIDS[selected];
      if (coord) {
        spin(true);
        globe.focus(...coord);
      }
      page = 0;
      locations();
      filtered();
      $("#nw-cc")
        .querySelector('[aria-pressed="true"]')
        ?.focus({ preventScroll: true });
    };
    update(d);
    return update;
  }

  function compute(box, d, opts) {
    const { L, q, nav, sample } = opts,
      el = wrap(box, { ...opts, compute: true });
    if (!d) {
      el.innerHTML =
        notice(
          L(
            "暫時無法取得算力資料。請確認快取數不超過輸入數，再重新查詢。",
            "No compute data. Check the cached input and try again.",
          ),
        ) +
        `<a href="${sample ? "#" : ""}/network?tab=compute">${L("重設", "Reset")}</a>`;
      return;
    }
    const usage = d.usage,
      total = usage.total,
      b = d.benchmark,
      measured = ["partial", "covered"].includes(b.state),
      showMeasured = measured && (sample || Date.now() < b.expiresAt * 1000);
    const work = showMeasured ? b.workload : null;
    const equivalent = (x) =>
      x == null ? "—" : x > 0 && x < 0.001 ? "<0.001" : fmt(x);
    const models = [...new Set(d.quotes.map((x) => x.model))].sort((a, b) =>
      a.localeCompare(b, "en", { numeric: true }),
    );
    const counts = new Map();
    for (const x of d.quotes)
      if (x.requests != null)
        counts.set(x.model, (counts.get(x.model) || 0) + 1);
    const preferred = [...models].sort(
      (a, b) => (counts.get(b) || 0) - (counts.get(a) || 0),
    )[0];
    const model = q.get("model") || preferred;
    const missingModel = model && !models.includes(model);
    const quotes = d.quotes
      .filter((x) => x.model === model)
      .sort(
        (a, b) =>
          (a.requests == null) - (b.requests == null) ||
          Number(b.requests) - Number(a.requests) ||
          a.operator.localeCompare(b.operator),
      );
    const offers = quotes.filter((x) => x.requests != null);
    const best = offers[0],
      last = offers.at(-1);
    const interval = q.get("seconds") || "86400";
    const label = (key, name, value) =>
      `<label>${name}<input name="${key}" type="number" inputmode="numeric" required min="0" max="10000000" step="1" value="${esc(value)}"></label>`;
    const stats = usage.coverage;
    const link = (url, value) =>
      sample ? value : `<a href="${esc(url)}">${value}</a>`;
    const range = best
      ? best.tokens === last.tokens
        ? fmt(best.tokens)
        : fmt(last.tokens) + " – " + fmt(best.tokens)
      : "—";
    const money = (n) => bolt(n);
    const unit = L("輸出 token / 秒", "output tokens / s");
    const measureNote = L(
      "由指定觀測者同時測試，每個資源僅納入一次。每次 1,024 個未快取輸入、128 個輸出，併發 1，持續 60 秒。加總各節點完成的輸出再除以 60，代表此負載的合計吞吐量。模型和分詞器不同，無法等同硬體峰值或 FLOPS。",
      "A designated observer tests unique resources concurrently for 60 seconds at concurrency one per resource. Each request has 1,024 fresh input and 128 output tokens. Completed output divided by 60 gives aggregate throughput for this workload. Models and tokenizers vary. This does not measure peak FLOPS.",
    );
    const expired = L(
      "量測已過期，請更新資料。公開報價仍可單獨試算。",
      "Observation expired. Refresh for current measurements. Quotes can be used separately.",
    );
    const none = measured
      ? expired
      : b.state === "disabled"
        ? L(
            "此節點尚未設定量測觀測者。公開報價仍可單獨試算。",
            "No observer configured. Public quotes can still be compared.",
          )
        : L(
            "尚無可核對的簽名量測。無法由節點數或交易量推算硬體上限。",
            "No verifiable observations. Peer count and transaction volume cannot establish peak capacity.",
          );
    const usageWarning = !stats
      ? L(
          "索引未啟用或尚未就緒，暫無法計算已結算交付速率。",
          "The index is unavailable. Settled throughput cannot be calculated.",
        )
      : !stats.synced && !sample
        ? L(
            "索引同步中，僅統計已取得的確定區塊。",
            "Indexing in progress. Only indexed, finalized blocks are counted.",
          )
        : usage.state !== "ok"
          ? L(
              "未涵蓋完整期間，請留意索引與有效樣本。",
              "Incomplete period. Check the index and sample count.",
            )
          : "";
    const meta = showMeasured
      ? `${fmt(b.operators)} / ${fmt(b.eligible)}${b.limited ? "+" : ""} ${L("家公開供應者", "public operators")}`
      : L("未取得量測", "No measurements");
    const measuredRows = showMeasured
      ? b.models
          .map(
            (x) =>
              `<tr><td>${esc(x.model)}</td><td class="bn-mono" title="${esc(x.revision)}">${short(x.revision)}</td><td class="bn-mono" title="${esc(x.tokenizer)}">${short(x.tokenizer)}</td><td>${fmt(x.operators)}</td><td>${fmt(x.completed)}</td><td>${fmt(x.outputPerSecond)}</td><td>${equivalent(x.secondsPerBolt)}</td></tr>`,
          )
          .join("")
      : "";
    const windows = [3600, 86400, 604800]
      .map((s, i) => {
        const p = new URLSearchParams(q);
        p.set("tab", "compute");
        p.set("seconds", s);
        return `<a href="${sample ? "#" : ""}/network?${esc(p)}" ${Number(interval) === s ? 'aria-current="page"' : ""}>${["1H", "24H", "7D"][i]}</a>`;
      })
      .join("");
    el.innerHTML = `<section class="bn-panel bn-metrics bn-lead">
  ${metric(showMeasured && b.state === "covered" ? L("全體公開供應者實測", "All public operators") : L("量測樣本合計", "Measured throughput"), showMeasured ? fmt(b.outputPerSecond) : "—", unit)}
  ${metric(L("量測涵蓋範圍", "Measured coverage"), showMeasured && !b.limited ? fmt((100 * b.operators) / Math.max(b.eligible, 1), 1) + "%" : "—", meta)}
  ${metric(L("1 BOLT 等效服務時間", "Time per BOLT"), equivalent(work?.secondsPerBolt), L("秒 · 同步量測負載", "seconds · measured mix"))}
  ${metric(L("已結算交付速率", "Settled throughput"), fmt(total?.outputPerSecond, 4), unit)}
  </section>
  <section class="bn-panel bn-pad bn-estimate">
    <div class="bn-top"><h2>${L("1 BOLT 可以換到多少算力？", "What can 1 BOLT buy?")}</h2>
      <span class="bn-mark">${L("報價區塊", "Quote block")} ${link("/block/" + d.height, "#" + fmt(d.height))}</span></div>
    <p>${L("選擇相同模型與請求內容，逐家比較公開 Locutus 報價。每個方案的預算都是 1 BOLT。", "Compare public Locutus quotes for one model and request mix. Each alternative uses a single 1 BOLT budget.")}</p>
    <form id="cost-mix">
    <label>${L("模型", "Model")}<select name="model" ${models.length ? "" : "disabled"}>${missingModel ? `<option disabled selected>${esc(model)}</option>` : ""}${models.map((m) => `<option value="${esc(m)}" ${m === model ? "selected" : ""}>${esc(m)}</option>`).join("") || "<option>—</option>"}</select></label>
    ${label("input", L("每次輸入", "Input / request"), d.input)}${label("cached", L("其中已快取", "Cached subset"), d.cached)}
    ${label("output", L("每次輸出", "Output / request"), d.output)}
    <button class="bn-btn bn-primary">${L("重新估算", "Estimate")}</button></form>
    <div id="bn-estimate-status" role="status"></div>
    <div id="bn-results"><div class="bn-metrics bn-quotes">
    ${metric(L("最多完整請求", "Most whole requests"), best ? fmt(best.requests) : "—", best ? money(best.costMicro) + " BOLT / " + L("次", "request") : "")}
    ${metric(L("輸入與輸出合計", "Input + output"), range, L("依供應者而異 · token", "By operator · tokens"))}
    ${metric(L("其中最多輸出", "Max output"), best ? fmt((BigInt(best.requests) * BigInt(d.output)).toString()) : "—", L("個輸出 token", "output tokens"))}</div>
    ${
      quotes.length
        ? table(
            [
              L("供應者", "Operator"),
              L("一般輸入", "Fresh"),
              L("快取輸入", "Cached"),
              L("輸出", "Output"),
              L("單次費用", "Per request"),
              L("可用次數", "Requests"),
              L("剩餘 BOLT", "BOLT left"),
            ],
            quotes
              .map(
                (x) =>
                  `<tr><td>${link("/borg/locutus/" + x.operator, short(x.operator))}</td><td>${money(x.input)}</td><td>${money(x.cached)}</td><td>${money(x.output)}</td><td>${money(x.costMicro)}</td><td>${fmt(x.requests)}</td><td>${x.requests == null ? "—" : money(1000000n - BigInt(x.requests) * BigInt(x.costMicro))}</td></tr>`,
              )
              .join(""),
          )
        : notice(
            L(
              missingModel
                ? "此模型目前沒有公開報價，請選擇其他模型。"
                : "目前沒有符合條件的公開模型報價。",
              missingModel
                ? "No public quotes for this model. Choose another model."
                : "No eligible public model quotes.",
            ),
          )
    }
    ${d.partial ? notice(L("超出查詢上限，只比較已取得的報價。", "Only quotes within the query limit are compared.")) : ""}
    ${quotes.some((x) => x.requests == null) ? notice(L("未列次數的報價為零、超出範圍，或不支援此快取條件。", "A missing estimate means zero price, unsupported cache conditions or out-of-range cost.")) : ""}
    </div>
    <p>${L("單價為每百萬 token 的 BOLT。一般輸入扣除快取量，每次費用進位至 0.000001 BOLT，再計算完整請求數。快取須在保留期間內命中。估算不含交易費、排隊與配額限制，報價不保證即時供應。", "Prices in BOLT per million tokens. Cached tokens are subtracted from fresh input. Round each request up to a micro-BOLT and count whole requests. Cache hits require a valid TTL. Fees, queues, and quotas are excluded. Registration does not guarantee current availability.")}</p>
  </section>
  <section class="bn-panel bn-pad" id="bn-measured">
    <div class="bn-top"><h2>${L("同步量測與涵蓋率", "Concurrent measurements")}</h2><button class="bn-btn" id="bn-refresh">${L("更新資料", "Refresh")}</button></div>
    ${
      showMeasured
        ? `<p>${utc(b.start)} – ${utc(b.end)} UTC · ${meta} · ${L("已確定區塊", "Finalized block")} ${link("/block/" + b.height, "#" + fmt(b.height))}</p>
    ${
      work?.secondsPerBolt != null
        ? `<div class="bn-metrics bn-quotes" id="bn-work">
      ${metric(L("60 秒量測的估計費用", "Estimated cost of the 60 s run"), money(work.windowCostMicro), "BOLT")}
      ${metric(L("1 BOLT 等效服務時間", "Equivalent time per BOLT"), equivalent(work.secondsPerBolt), L("秒 · 所有樣本同時運算", "seconds · measured providers together"))}
      ${metric(L("1 BOLT 等效輸出", "Equivalent output per BOLT"), equivalent(work.outputPerBolt), L("輸出 token · 按量測組合", "output tokens · measured mix"))}
      </div>
      <p>${L("以報價區塊的單價，逐家計算 1,024 個一般輸入和 128 個輸出的單次費用，再乘上各家完成次數後加總。60 秒除以這筆 BOLT 費用，即為 1 BOLT 的等效秒數。固定使用量測負載，與上方自訂試算分開。此數值為比例估算，實際服務按完整請求收費。", "For each operator, price a request of 1,024 fresh input and 128 output tokens at the quote block, multiply by its completion count and sum the costs. Divide 60 seconds by that BOLT cost. This proportional estimate uses the fixed measured workload independently of the editable calculator. Actual requests are billed individually.")}</p>`
        : notice(
            L(
              "缺少有效報價或完成量，暫無法換算等效服務時間。",
              "Equivalent time needs a positive quote for every completed workload.",
            ),
          )
    }
    ${table([L("模型", "Model"), L("版本雜湊", "Revision"), L("分詞器", "Tokenizer"), L("供應者", "Operators"), L("完成次數", "Completed"), unit, L("秒 / BOLT", "s / BOLT")], measuredRows)}
    ${b.state !== "covered" ? notice(L("僅加總有可用樣本的供應者，未推算其他節點。", "Only observed operators are summed. No extrapolation to unseen nodes.")) : ""}
    <p>${L("觀測者", "Observer")} <span class="bn-mono">${esc(b.observer)}</span> · ${L("有效至", "Valid until")} ${utc(b.expiresAt)} UTC</p>
    ${
      sample
        ? ""
        : `<details><summary>${L("查看簽名量測證據", "View signed observation")}</summary>
    <p>${L("量測錨定區塊", "Observation block")} ${link("/block/" + b.height, "#" + fmt(b.height))} · ${L("摘要", "Digest")} <span class="bn-mono">${esc(b.digest)}</span></p>
    <button id="bn-export" class="bn-btn">${L("下載簽名紀錄", "Download signed report")}</button>
    <p>${L("可用 borg-chain verify-benchmark 核對指定觀測者、鏈別、區塊雜湊與有效時間。簽名涵蓋量測紀錄，報價另取自鏈上。", "Use borg-chain verify-benchmark to check the observer, network, block hash and expiry. The signature covers measurements. Quotes are fetched separately from the chain.")}</p>
    <pre>${esc(JSON.stringify(b.proof, null, 2))}</pre></details>`
    }`
        : notice(none)
    }
    <p>${measureNote}</p>
  </section>
  <section class="bn-panel bn-pad"><div class="bn-top"><h2>${L("鏈上已結算推論", "Settled inference")}</h2><div class="bn-tabs">${windows}</div></div>
    <p>${usage.start ? utc(usage.start) + " – " + utc(usage.end) + " UTC" : L("等待完整觀測資料", "Waiting for history")}</p>
    <div class="bn-metrics">
    ${metric(L("已結算工作", "Settled jobs"), fmt(total?.jobs), L("筆", "jobs"))}
    ${metric(L("交付供應者", "Providers"), fmt(total?.providers), L("家", "operators"))}
    ${metric(L("高峰分鐘", "Peak minute"), fmt(total?.peakMinutePerSecond, 4), unit)}
    ${metric(L("輸入 / 輸出", "Input / output"), total ? fmt(total.input) + " / " + fmt(total.output) : "—", "token")}
    </div>
    ${
      total?.jobs
        ? table(
            [
              L("市場模型", "Market model"),
              L("工作數", "Jobs"),
              L("供應者", "Operators"),
              L("輸出 token", "Output tokens"),
              unit,
            ],
            usage.models
              .map(
                (x) =>
                  `<tr><td>#${esc(x.id)}</td><td>${fmt(x.usage.jobs)}</td><td>${fmt(x.usage.providers)}</td><td>${fmt(x.usage.output)}</td><td>${fmt(x.usage.outputPerSecond, 4)}</td></tr>`,
              )
              .join(""),
          )
        : notice(
            L(
              "尚無可核對的已結算推論樣本。",
              "No finalized delivery samples in this period.",
            ),
          )
    }
    <p>${L("依 ComputeMarket 交付時間，加總其後已結算的輸出 token，除以實際觀測秒數。高峰取完整一分鐘。未揭露 token 數的通道憑證不計入。此數字和同步量測各自獨立。", "Sum ComputeMarket output by delivery time after finalized settlement, divided by observed seconds. Peaks use full minutes. Vouchers without token counts are excluded. This rate is separate from concurrent measurements.")}</p>
    ${usageWarning ? notice(usageWarning) : ""}
    <p>${stats ? L("索引高度", "Indexed") + " " + fmt(stats.indexed) + " / " + fmt(stats.head) + " · " + L("確定至", "Finalized") + " #" + fmt(stats.finalized) + (stats.hasGaps ? L(" · 歷史有缺口", " · Index has gaps") : "") : L("索引未啟用或尚未同步", "Index unavailable")}</p></section>`;
    const form = el.querySelector("#cost-mix"),
      f = form.elements;
    const change = () => {
      f.cached.max = f.input.value;
      f.input.setCustomValidity(
        Number(f.input.value) + Number(f.output.value) > 0
          ? ""
          : L("請輸入有效的 token 數", "Enter a positive token count."),
      );
      el.querySelector("#bn-results").hidden = true;
      el.querySelector("#bn-estimate-status").textContent = L(
        "輸入已變更，請重新估算。",
        "Inputs changed. Recalculate to compare quotes.",
      );
    };
    f.cached.max = d.input;
    form.oninput = change;
    f.model.onchange = () => form.requestSubmit();
    form.onsubmit = (e) => {
      e.preventDefault();
      const params = new URLSearchParams(new FormData(form));
      params.set("tab", "compute");
      params.set("seconds", interval);
      nav("/network?" + params);
    };
    el.querySelector("#bn-refresh").onclick = opts.refresh;
    if (showMeasured && !sample) {
      el.querySelector("#bn-export").onclick = () => {
        if (!el.isConnected || Date.now() >= b.expiresAt * 1000) return;
        const url = URL.createObjectURL(
          new Blob([JSON.stringify(b.proof)], {
            type: "application/json",
          }),
        );
        const a = document.createElement("a");
        a.href = url;
        a.download = "BorgChain-observation-" + b.digest.slice(2, 18) + ".json";
        a.click();
        setTimeout(() => URL.revokeObjectURL(url), 5000);
      };
      const expire = () => {
        if (!el.isConnected) return;
        if (Date.now() >= b.expiresAt * 1000) {
          el.querySelector("#bn-measured").innerHTML =
            notice(expired) +
            '<button class="bn-btn">' +
            L("更新資料", "Refresh") +
            "</button>";
          el.querySelector("#bn-measured button").onclick = opts.refresh;
          el.querySelectorAll(".bn-lead>div:nth-child(-n+3)").forEach((x) => {
            x.querySelector("strong").textContent = "—";
            x.querySelector("small").textContent = L("量測已過期", "Expired");
          });
        } else setTimeout(expire, 1000);
      };
      expire();
    }
  }
  return { map, compute };
})();
