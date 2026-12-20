// Info: (20261220 - Luphia) Certificate proofs, local comparisons and exports share the same checked evidence.
(() => {
  "use strict";
  const { icon, head, note, empty, current } = EXT.v2;
  const $ = (id) => document.getElementById(id);
  const L = (zh, en) => tr(zh, en);
  let recent = [],
    lookup = 0;
  const canonical = (raw) => V.formatCode(V.encodeCode(raw));
  const records = async (_, q) => {
    const id = EXT.v2.serial;
    if (q.get("mode") === "proof") return pageVerify();
    if (q.get("mode") === "new") return pageRecords();
    $app.innerHTML = `<div class="vx-network"><h1>${icon("seal", 25)} ${L("存證證書", "Certificates")}</h1>
  <div class="vx-actions"><a class="vx-btn" href="/verify?mode=proof">${t("cv.adv")}</a>
  <a class="vx-btn primary" href="/verify?mode=new">${L("建立證書", "Create certificate")}</a></div></div>
  <div class="vx-panel vx-pad vx-lookup">
    <h2>${L("查驗鏈上證書", "Look up a certificate")}</h2>
    <p class="vx-muted">${L("輸入 16 碼證書編號，核對鏈上證據後即可在本機比對檔案。", "Enter a 16-character code to verify the record, then check files locally.")}</p>
    <form id="cfind"><input class="mono" id="ccode" aria-label="${L("證書編號", "Certificate code")}" spellcheck="false" autocomplete="off" maxlength="32" required placeholder="XXXX-XXXX-XXXX-XXXX"><button class="vx-btn primary">${icon("search")} ${L("查驗", "Verify")}</button></form>
    <div id="cfind-st" role="status"></div>
    <p class="vx-muted">${esc(location.origin)} <span id="cert-state"></span></p>
  </div>
  <section class="vx-panel">${head(L("本頁最近查驗", "Verified in this tab"))}
  ${recent.map((r) => `<a class="vx-record" href="/cert/${r.code}">${icon("seal")} <b class="mono">${r.code}</b><span>#${num(r.block)}</span>${icon("arrow")}</a>`).join("") || empty(L("尚無查驗紀錄。僅在此頁記憶體保留最近 10 筆。", "No history yet. Up to ten lookups are kept in memory."))}</section>`;
    $("cfind").onsubmit = (e) => {
      e.preventDefault();
      const raw = V.decodeCode($("ccode").value);
      if (!raw) {
        $("cfind-st").textContent = t("cv.find.bad");
        return;
      }
      nav("/cert/" + canonical(raw));
    };
    const cfg = await api("status").catch(() => null);
    if (current(id))
      $("cert-state").textContent = !cfg
        ? L("節點離線", "Node offline")
        : cfg.certificates
          ? " · Chain " + cfg.chainId
          : L("尚未啟用存證合約", "Certificates disabled on this node");
  };
  EXT.pages.verify = EXT.pages.records = records;

  async function read(path) {
    if (
      !/^(status|borg\/identity|cert\/[0-9A-Z-]+|(?:raw\/)?block\/\d+)$/.test(
        path,
      )
    )
      throw Error("invalid");
    const r = await fetch("/api/" + path, {
      cache: "no-store",
      redirect: "error",
      referrerPolicy: "no-referrer",
      credentials: "omit",
      signal: AbortSignal.timeout(20000),
    });
    if (!r.ok)
      throw Error(
        path.startsWith("cert/") && r.status === 404 ? "missing" : "offline",
      );
    return r.json();
  }

  async function evidence(code) {
    const [s, identity] = await Promise.all([
      read("status"),
      read("borg/identity"),
    ]);
    if (!s.certificates?.contract) throw Error("disabled");
    const proof = await V.loadCertificate(code, read);
    const c = proof.cert;
    const block = await read("block/" + c.block);
    const ev = proof.event;
    if (
      !proof.ok ||
      c.contract.toLowerCase() !== s.certificates.contract.toLowerCase() ||
      c.block !== block.number ||
      block.hash !== proof.blockHash ||
      block.timestamp !== c.issuedAt ||
      !Number.isSafeInteger(s.finalized) ||
      !Number.isSafeInteger(s.head.number) ||
      s.head.number < c.block ||
      s.finalized > s.head.number ||
      s.chainId !== identity.chainId ||
      s.genesis !== identity.genesis ||
      !/^0x[\da-f]{64}$/i.test(s.genesis) ||
      !Number.isSafeInteger(s.chainId) ||
      !Number.isFinite(new Date(c.issuedAt * 1000).getTime()) ||
      ev.manifest !== c.manifest ||
      ev.deal !== c.deal.id ||
      V.cidString(ev.dealRoot) !== c.deal.root
    )
      throw Error("invalid");
    return {
      proof,
      code,
      origin: location.origin,
      chain: s.chainId,
      genesis: s.genesis,
      block: c.block,
      blockHash: block.hash,
      issuer: c.issuer,
      contract: c.contract,
      issuedAt: c.issuedAt,
      files: proof.files,
      root: c.root,
      finalized: s.finalized >= c.block && block.final === true,
    };
  }

  const modules = new Map();
  function load(name) {
    if (!modules.has(name))
      modules.set(
        name,
        new Promise((resolve, reject) => {
          const script = document.createElement("script");
          script.src = "/assets/" + name + ".js";
          script.onload = resolve;
          script.onerror = () => {
            modules.delete(name);
            reject(Error("script"));
          };
          document.head.appendChild(script);
        }),
      );
    return modules.get(name);
  }

  function save(blob, name) {
    const a = document.createElement("a");
    const url = URL.createObjectURL(blob);
    a.href = url;
    a.download = name;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 5000);
  }
  function certificateSeal(c) {
    const state = c.sample ? "sample" : c.finalized ? "verified" : "pending";
    const label = {
      sample: L("範例證書", "Sample certificate"),
      pending: L("等待區塊確定", "Awaiting finality"),
      verified: L("存證已驗證", "Record verified"),
    }[state];
    const note = c.sample
      ? L("未查詢鏈上資料", "No chain lookup")
      : L("證據與節點區塊一致", "Evidence matches node block");
    const symbol = {
      sample: '<path fill="currentColor" d="M88 48 61 81h15l-6 23 28-34H83z"/>',
      pending: '<circle cx="80" cy="76" r="18"/><path d="M80 64v13l9 5"/>',
      verified: '<path d="m61 76 13 13 25-28" stroke-width="8"/>',
    }[state];
    return `<div class="seal-head ${state}">
        <svg class="cert-seal" viewBox="0 0 160 160" aria-hidden="true">
         <defs>
           <path id="seal-top" d="M28 80a52 52 0 0 1 104 0"/>
           <path id="seal-bottom" d="M18 80a62 62 0 0 0 124 0"/>
           <path id="seal-tick" d="M80 3v6m-3-4 3-2 3 2"/>
         </defs>
         <g stroke="currentColor" fill="none">
          ${Array.from({ length: 80 }, (_, i) => `<use href="#seal-tick" transform="rotate(${i * 4.5} 80 80)"/>`).join("")}
          <circle cx="80" cy="80" r="70" stroke-width="2"/>
          <circle cx="80" cy="80" r="66" opacity=".7"/>
          <circle cx="80" cy="80" r="47"/>
          <circle cx="80" cy="80" r="43" stroke-dasharray="1 3" opacity=".7"/>
          <path d="M80 44 111 56v21q0 22-31 39-31-17-31-39V56Z" fill="currentColor" fill-opacity=".09" stroke-width="2.5"/>
          <g stroke-width="3.5" stroke-linejoin="round" stroke-linecap="round">${symbol}</g>
         </g>
         <g fill="currentColor" text-anchor="middle" font-family="Arial,sans-serif" font-weight="bold" font-size="12" letter-spacing="2.4">
          <text><textPath href="#seal-top" startOffset="50%">BORGCHAIN</textPath></text>
          <text><textPath href="#seal-bottom" startOffset="50%">${state.toUpperCase()}</textPath></text>
          <path d="m23 74 2 4 4 2-4 2-2 4-2-4-4-2 4-2Zm114 0 2 4 4 2-4 2-2 4-2-4-4-2 4-2Z"/>
         </g>
        </svg>
        <div><strong>${label}</strong><small>${note}</small></div>
        <h2 class="mono">${c.code}</h2>
        ${c.sample ? `<div>${c.title()}</div>` : ""}
        </div>`;
  }

  const detail = (label, value) =>
    `<div><dt>${label}</dt><dd class="mono">${value}</dd></div>`;
  function render(c) {
    const d = c.proof.cert.deal;
    const until = c.issuedAt + (d.endEpoch - d.startEpoch) * d.epochSeconds;
    const keep =
      d.closed || d.epoch >= d.endEpoch
        ? t("ct.keep.over")
        : t("ct.keep.v", { n: d.replicas, until: dayOf(until) });
    $app.innerHTML = `<div class="vx-network"><a href="/verify">← ${L("存證查詢", "Certificate lookup")}</a>
  <div class="vx-actions no-print"><button class="vx-btn" id="recheck">${L("重新查驗", "Recheck")}</button>
  <button class="vx-btn" data-copy="${esc(location.origin + "/cert/" + c.code)}" id="ccopy">${t("ct.copy")}</button><button class="vx-btn" id="cprint">${t("ct.print")}</button>
  <button class="vx-btn primary" id="cert-pdf">${L("下載證書 PDF", "Download PDF")}</button></div></div>
  <div class="vx-proof">
    <section class="vx-panel vx-pad"><h1>${L("存證證書", "Certificate of evidence")}</h1>
    <div id="seal">${certificateSeal(c)}</div>
    <dl>${detail(L("建立時間", "Issued"), esc(dateOf(c.issuedAt)))}
    ${detail(L("建立者", "Issuer"), `<a href="/address/${esc(c.issuer)}">${esc(c.issuer)}</a>`)}
    ${detail(L("區塊", "Block"), `<a href="/block/${c.block}">#${num(c.block)} · ${esc(c.blockHash)}</a>`)}
    ${detail(L("檔案 Merkle 根", "File Merkle root"), esc(c.root))}
    ${detail(L("合約", "Contract") + " · Chain " + c.chain, `<a href="/address/${esc(c.contract)}">${esc(c.contract)}</a>`)}
    ${detail(t("ct.public"), c.proof.cert.public ? t("ct.public.y") : t("ct.public.n"))}
    ${detail(t("ct.keep"), esc(keep))}</dl>
    <p class="vx-muted">${L("已核對節點回傳的區塊標頭、收據根、發證事件及檔案 Merkle 根。最終確定狀態依此節點回報。", "Checked the node’s header, receipt root, issuance log and file Merkle root. Finality is reported by this node.")}</p>
    </section>
    <div><section class="vx-panel vx-pad no-print">
    <h2>${L("驗證檔案", "Check your files")}</h2><p class="vx-muted">${L("檔案、檔名和比對結果只留在這部裝置。每次選擇會重新比對整批檔案。", "Files, names and results stay on this device. Each selection checks a new batch.")}</p>
    <label class="vx-drop" id="vdrop"><input type="file" id="vfiles" multiple>${icon("seal", 30)} <b>${L("選擇或拖入檔案", "Choose or drop files")}</b>
    <span class="vx-muted">SHA-256 · Keccak-256 · ${L("大小", "Size")}</span></label>
    <div id="vmatch" aria-live="polite"></div></section>
    <section class="vx-panel vx-pad"><h2>${L("第三方查驗", "Verify independently")}</h2>
    <div class="vx-qr"><div id="cert-qr"></div><p class="vx-muted" id="qr-hint"></p></div>
    <p class="vx-muted">${L("掃描前請核對網域與鏈別。PDF 保存查驗當下的標章，未加數位簽章，也不含本機比對結果。", "Check the domain and chain. The unsigned PDF records the seal at download time and excludes local comparisons.")}</p>
    <div role="status" id="pdf-error"></div></section></div>
  </div>
  <section class="vx-panel vx-pad"><h2>${L("鏈上檔案指紋", "File fingerprints")} · ${c.files.length}</h2>
  ${c.files
    .map(
      (
        f,
        i,
      ) => `<div class="vx-fingerprint"><b>#${i + 1} · ${num(f.size)} bytes</b><div class="vx-actions no-print">
  <button class="vx-btn" data-proof="${i}">${L("證明檔", "Proof JSON")}</button>${c.proof.cert.public ? `<button class="vx-btn" data-dl="${i}">${t("ct.dl.btn")}</button>` : ""}</div>
  <dl>${detail("SHA-256", esc(f.sha256))}${detail("Keccak-256", esc(f.keccak256))}</dl></div>`,
    )
    .join("")}</section>`;
  }

  async function certificate([arg]) {
    const id = EXT.v2.serial;
    const ticket = ++lookup;
    const valid = () => current(id) && ticket === lookup;
    const raw = V.decodeCode(arg);
    if (!raw) throw Error(t("cv.find.bad"));
    const code = canonical(raw);
    if (code !== arg) history.replaceState(null, "", "/cert/" + code);
    const unavailable = (e) => {
      if (!valid()) return;
      const message =
        {
          missing: t("ct.none"),
          disabled: L(
            "此節點未啟用存證合約。",
            "This node has no certificate contract.",
          ),
          offline: L("無法取得鏈上證據。", "Evidence unavailable."),
        }[e.message] ||
        L(
          "無法核對鏈上證據。請確認網路連線、鏈別及證書編號後再試。",
          "Could not verify chain evidence. Check your connection, network and code.",
        );
      ++lookup;
      $app.innerHTML = `<section class="vx-panel vx-pad"><h1 class="mono">${code}</h1>${note(message)}
      <div class="vx-actions"><button class="vx-btn" id="recheck">${L("重新查驗", "Recheck")}</button><a class="vx-btn" href="/verify">${L("查詢其他證書", "Look up another")}</a></div></section>`;
      $("recheck").onclick = route;
    };
    let c;
    try {
      c = await evidence(code);
    } catch (e) {
      unavailable(e);
      return;
    }
    if (!valid()) return;
    recent = [
      { code, block: c.block },
      ...recent.filter((x) => x.code !== code),
    ].slice(0, 10);
    render(c);
    let busy = null;
    // Info: (20261220 - Luphia) A changed chain, contract or block invalidates the previous comparison and its downloads.
    const refresh = () =>
      (busy ??= (async () => {
        try {
          const fresh = await evidence(code);
          if (!valid()) return false;
          if (
            [
              "blockHash",
              "chain",
              "genesis",
              "contract",
              "root",
              "issuer",
            ].some((k) => fresh[k] !== c[k])
          )
            throw Error("changed");
          if (c.finalized !== fresh.finalized)
            $("seal").innerHTML = certificateSeal(fresh);
          c = fresh;
          return true;
        } catch (e) {
          unavailable(e);
          return false;
        } finally {
          busy = null;
        }
      })());
    $("recheck").onclick = route;
    $("cprint").onclick = async () => {
      if (await refresh()) window.print();
    };
    const ready = Promise.all([load("qr"), load("certificate")])
      .then(() => {
        if (!valid()) return;
        const qr = BorgCertificatePDF.target(c);
        $("cert-qr").replaceChildren(BorgCertificatePDF.qrCanvas(qr.text));
        $("qr-hint").textContent = qr.url
          ? qr.text
          : L(
              "本機 QR Code 僅含鏈 ID、證書編號與 Merkle 根。請在可信任的節點輸入編號。",
              "Local QR contains only chain ID, code and Merkle root. Enter the code on a trusted node.",
            );
      })
      .catch(() => {
        if (valid())
          $("qr-hint").textContent = L("QR Code 載入失敗", "QR unavailable");
      });
    $("cert-pdf").onclick = async (e) => {
      const b = e.currentTarget;
      b.disabled = true;
      const old = b.textContent;
      b.textContent = L("製作中…", "Preparing…");
      try {
        if (!(await refresh())) return;
        await Promise.all([ready, load("pdf-lib")]);
        if (!valid()) return;
        const bytes = await BorgCertificatePDF.build(
          c,
          document.querySelector(".cert-seal"),
          lang === "en",
        );
        if (valid())
          save(
            new Blob([bytes], { type: "application/pdf" }),
            `BorgChain-${code}.pdf`,
          );
      } catch {
        if (valid())
          $("pdf-error").textContent = L(
            "PDF 輸出失敗，請重新查驗。",
            "PDF unavailable. Recheck and retry.",
          );
      } finally {
        b.disabled = false;
        b.textContent = old;
      }
    };
    let batch = 0;
    async function compare(files) {
      if (!files.length) return;
      const key = ++batch;
      const out = $("vmatch");
      out.textContent = t("v.hashing");
      if (!(await refresh()) || key !== batch) return;
      const matched = new Set();
      const results = [];
      let errors = 0;
      for (const file of files) {
        let label,
          ok = false;
        try {
          const h = await V.hashFile(file, null, VERIFY_URL);
          if (!valid() || key !== batch) return;
          const i = c.files.findIndex(
            (f, n) => !matched.has(n) && V.matchFile([f], h) === 0,
          );
          if (i >= 0) {
            matched.add(i);
            ok = true;
            label = L("符合", "Match") + " #" + (i + 1);
          } else if (V.matchFile(c.files, h) >= 0)
            label = L("重複檔案", "Duplicate");
          else if (c.files.some((f) => f.size === h.size))
            label = L("雜湊不符", "Hash mismatch");
          else label = L("大小不符", "Size mismatch");
        } catch {
          label = L("無法讀取", "Could not read file");
        }
        if (!valid() || key !== batch) return;
        if (!ok) errors++;
        results.push(
          `<div><span>${esc(file.name)}</span><b class="${ok ? "match-ok" : "match-no"}">${label}</b></div>`,
        );
        out.innerHTML = `<strong>${matched.size} / ${c.files.length} · ${errors ? L("有未符合的檔案", "Unmatched files") : matched.size === c.files.length ? L("全部符合", "All match") : L("尚缺", "Missing") + " " + (c.files.length - matched.size)}</strong>${results.join("")}`;
      }
    }
    const input = $("vfiles"),
      drop = $("vdrop");
    input.onchange = () => {
      compare([...input.files]);
      input.value = "";
    };
    drop.ondragover = (e) => {
      e.preventDefault();
      drop.classList.add("over");
    };
    drop.ondragleave = () => drop.classList.remove("over");
    drop.ondrop = (e) => {
      e.preventDefault();
      drop.classList.remove("over");
      compare([...e.dataTransfer.files]);
    };
    for (const b of $app.querySelectorAll("[data-proof]"))
      b.onclick = async () => {
        if (!(await refresh())) return;
        const i = Number(b.dataset.proof);
        save(
          new Blob(
            [JSON.stringify(V.certProofFile(c.proof, i, c.chain), null, 2)],
            { type: "application/json" },
          ),
          `${code}-${i + 1}.json`,
        );
      };
    for (const b of $app.querySelectorAll("[data-dl]"))
      b.onclick = async () => {
        if (!(await refresh())) return;
        const i = Number(b.dataset.dl);
        b.disabled = true;
        try {
          const blob = await V.downloadFile(
            c.proof,
            i,
            async (cid) => {
              const r = await fetch(
                "/ipfs/" + encodeURIComponent(cid) + "?format=raw",
                { redirect: "error", referrerPolicy: "no-referrer" },
              );
              if (!r.ok) throw Error();
              return new Uint8Array(await r.arrayBuffer());
            },
            (p) => (b.textContent = t("ct.dl.ing", { p: Math.round(p * 100) })),
          );
          const ext = sniffExt(
            new Uint8Array(await blob.slice(0, 8).arrayBuffer()),
          );
          if (valid()) save(blob, `${code}-${i + 1}${ext}`);
          b.textContent = t("ct.dl.btn");
        } catch {
          b.textContent = L("取檔失敗", "Download failed");
        } finally {
          b.disabled = false;
        }
      };
    again = () => {
      if (valid()) refresh();
    };
  }
  let again = () => {};
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) again();
  });
  window.addEventListener("offline", () => again());
  EXT.pages.cert = certificate;
})();
