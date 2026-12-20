// Info: (20261220 - Luphia) Render the seal and localized typography locally. Keep identifiers selectable in the PDF.
window.BorgCertificatePDF = (() => {
  function target(c) {
    if (!c.sample) {
      const url = new URL(c.origin);
      const host = url.hostname.toLowerCase().replace(/\.$/, "");
      const local =
        !host.includes(".") ||
        /\.(localhost|local|internal|lan|home)$/.test(host) ||
        /^(0|10|127|169\.254|192\.168|172\.(1[6-9]|2\d|3[01])|100\.(6[4-9]|[78]\d|9\d|1[01]\d|12[0-7]))\./.test(
          host,
        );
      if (url.protocol === "https:" && !local)
        return {
          url: true,
          text: url.origin + "/cert/" + encodeURIComponent(c.code),
        };
    }
    return {
      url: false,
      text: [
        "BorgChain",
        c.sample ? "SAMPLE" : "Chain " + c.chain,
        c.code,
        "Root " + c.root,
      ].join("\n"),
    };
  }

  function qrCanvas(text) {
    const m = BorgQR.create(text, { errorCorrectionLevel: "M" }).modules;
    const canvas = document.createElement("canvas"),
      scale = 10;
    canvas.width = canvas.height = (m.size + 8) * scale;
    const ctx = canvas.getContext("2d");
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.fillStyle = "#07182e";
    for (let y = 0; y < m.size; y++)
      for (let x = 0; x < m.size; x++)
        if (m.get(y, x))
          ctx.fillRect((x + 4) * scale, (y + 4) * scale, scale, scale);
    return canvas;
  }

  async function build(c, seal, english) {
    const { PDFDocument, StandardFonts, rgb, PDFName, PDFString } = PDFLib;
    const L = (zh, en) => (english ? en : zh);
    const doc = await PDFDocument.create();
    const [mono, bold] = await Promise.all([
      doc.embedFont(StandardFonts.Courier),
      doc.embedFont(StandardFonts.CourierBold),
    ]);
    const link = target(c),
      ink = "#122945",
      muted = "#536884",
      blue = "#175cb8";
    const accent = c.sample ? "#98560b" : c.finalized ? "#00775c" : blue;
    const status = c.sample
      ? L("範例證書 · 未查詢鏈上資料", "SAMPLE · No chain lookup")
      : c.finalized
        ? L("存證已驗證 · 區塊已確定", "VERIFIED · Finalized block")
        : L("證據一致 · 等待區塊確定", "PENDING · Awaiting block finality");
    doc.setTitle(
      "BorgChain " + (c.sample ? "Sample " : "") + "Certificate " + c.code,
    );
    doc.setAuthor("BorgChain Explorer");
    const width = 595.28,
      height = 841.89;
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(width * 3);
    canvas.height = Math.round(height * 3);
    const ctx = canvas.getContext("2d");
    ctx.scale(canvas.width / width, canvas.height / height);
    const stamp = seal.cloneNode(true);
    stamp.setAttribute("width", "480");
    stamp.setAttribute("height", "480");
    const img = new Image();
    img.src =
      "data:image/svg+xml;charset=utf-8," +
      encodeURIComponent(
        new XMLSerializer()
          .serializeToString(stamp)
          .replaceAll("currentColor", accent),
      );
    await img.decode();
    const qr = qrCanvas(link.text);
    const pages = c.files.length === 1 ? 1 : 1 + Math.ceil(c.files.length / 7);
    const label = (
      s,
      x,
      y,
      size = 10,
      color = muted,
      weight = 500,
      max = 490,
    ) => {
      ctx.fillStyle = color;
      ctx.font =
        weight +
        " " +
        size +
        'px "Helvetica Neue", Arial, "PingFang TC", sans-serif';
      ctx.fillText(s, x, y, max);
    };
    const line = (y, x = 46, end = 549) => {
      ctx.fillStyle = "#d4dfeb";
      ctx.fillRect(x, y, end - x, 0.7);
    };
    for (let i = 0; i < pages; i++) {
      const page = doc.addPage([width, height]);
      ctx.fillStyle = "white";
      ctx.fillRect(0, 0, width, height);
      ctx.strokeStyle = "#c4d4e7";
      ctx.lineWidth = 1;
      ctx.strokeRect(21, 21, width - 42, height - 42);
      ctx.fillStyle = blue;
      ctx.fillRect(46, 21, 74, 4);
      const runs = [];
      const value = (s, x, y, size = 10, strong = false, max = 500) => {
        const font = strong ? bold : mono;
        const text = String(s);
        runs.push({
          text,
          x,
          y: height - y,
          font,
          size: Math.min(size, max / font.widthOfTextAtSize(text, 1)),
          color: rgb(0.065, 0.157, 0.28),
        });
      };
      const field = (title, v, y) => {
        label(title, 46, y);
        value(v, 46, y + 18, 10.8);
      };
      label("B O R G C H A I N   /   E X P L O R E R", 46, 60, 10, blue, 700);
      label(
        i
          ? L("存證檔案清單", "Recorded files")
          : L("區塊鏈存證證書", "Certificate of record"),
        46,
        101,
        26,
        ink,
        700,
        365,
      );
      value(c.code, 46, 134, 19, true);
      label(status, 46, 159, 11, accent, 700, 350);
      ctx.drawImage(img, 412, 42, 134, 134);
      line(189);
      if (i === 0) {
        field(
          L("建立時間", "Issued"),
          new Date(c.issuedAt * 1000)
            .toISOString()
            .slice(0, 19)
            .replace("T", " ") + " UTC",
          215,
        );
        label(L("區塊高度", "Block height"), 262, 215);
        value(c.block, 262, 233, 11, true);
        label(L("存證檔案數", "Recorded files"), 435, 215);
        value(c.files.length, 435, 233, 11, true);
        field(L("建立者", "Issuer"), c.issuer, 261);
        field(L("區塊雜湊", "Block hash"), c.blockHash, 306);
        field(L("檔案 Merkle 根", "File Merkle root"), c.root, 351);
        if (!c.sample)
          field(
            L("存證合約", "Certificate contract") + "  /  Chain ID " + c.chain,
            c.contract,
            396,
          );
        else
          label(
            L(
              "離線示範資料，不能作為鏈上存證。",
              "Offline example only. This is not an on-chain record.",
            ),
            46,
            408,
            11,
            accent,
            600,
          );
        line(432);
        if (c.files.length === 1) {
          const f = c.files[0];
          label(
            L("檔案指紋", "File fingerprints") + "   /   " + f.size + " bytes",
            46,
            460,
            12,
            ink,
            650,
          );
          field("SHA-256", f.sha256, 486);
          field("Keccak-256", f.keccak256, 531);
        } else {
          label(L("多檔存證", "Multiple files"), 46, 471, 15, ink, 650);
          label(
            L(
              "各檔案的大小與兩種雜湊列於附頁，請按序號核對。",
              "See the following pages for individual file sizes and hashes.",
            ),
            46,
            500,
            11,
          );
        }
        ctx.fillStyle = "#f0f5fc";
        ctx.fillRect(38, 580, 519, 174);
        ctx.drawImage(qr, 50, 595, 144, 144);
        label(
          link.url
            ? L("掃碼查驗證書", "Scan to verify")
            : L("掃碼讀取證據摘要", "Scan for record details"),
          210,
          614,
          16,
          ink,
          700,
          322,
        );
        const guidance = link.url
          ? [
              L(
                "確認網址與鏈別，再以原始檔案比對。",
                "Check the domain and chain, then verify the original file.",
              ),
            ]
          : c.sample
            ? [
                L(
                  "範例 QR Code 僅包含代碼與 Merkle 根。",
                  "Sample QR contains the code and Merkle root.",
                ),
                L(
                  "可在設計稿搜尋證書代碼，開啟範例。",
                  "Search for the code in the preview to view this sample.",
                ),
              ]
            : [
                L(
                  "請在可信任的 Explorer 輸入證書代碼，",
                  "Enter this code in a trusted Explorer.",
                ),
                L(
                  "核對鏈別與 Merkle 根，再比對原始檔案。",
                  "Check the chain and root, then verify the original file.",
                ),
              ];
        guidance.forEach((t, n) =>
          label(t, 210, 641 + n * 17, 10, muted, 500, 320),
        );
        if (link.url) {
          const lines = link.text.match(/.{1,53}/g);
          lines.forEach((v, n) => value(v, 210, 663 + n * 12, 9.8, true, 326));
          const annotation = doc.context.obj({
            Type: "Annot",
            Subtype: "Link",
            Rect: [38, height - 754, 557, height - 580],
            Border: [0, 0, 0],
            A: { S: "URI", URI: PDFString.of(link.text) },
          });
          page.node.set(
            PDFName.of("Annots"),
            doc.context.obj([doc.context.register(annotation)]),
          );
        } else value(c.code, 210, 699, 14, true);
      } else {
        c.files.slice((i - 1) * 7, i * 7).forEach((f, n) => {
          const y = 214 + n * 80;
          label(
            "#" + ((i - 1) * 7 + n + 1) + "   /   " + f.size + " bytes",
            46,
            y,
            11,
            ink,
            700,
          );
          for (const [j, alg, key] of [
            [1, "SHA-256", "sha256"],
            [2, "Keccak-256", "keccak256"],
          ]) {
            label(alg, 46, y + 18 * j, 9);
            value(f[key], 111, y + 18 * j, 10, false, 436);
          }
          line(y + 54);
        });
      }
      label(
        L(
          "標章反映查驗當時的證書狀態，請另行核對原始檔案。",
          "The seal reflects the record at lookup. Verify the original file separately.",
        ),
        46,
        796,
        9,
        muted,
        500,
        425,
      );
      value(i + 1 + " / " + pages, 497, 796, 10);
      const background = await doc.embedPng(canvas.toDataURL("image/png"));
      page.drawImage(background, { x: 0, y: 0, width, height });
      for (const { text, ...opts } of runs) page.drawText(text, opts);
    }
    return doc.save();
  }
  return { target, qrCanvas, build };
})();
