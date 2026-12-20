// Info: (20261220 - Luphia) Chromium smoke and privacy checks against the Rust explorer_v2 integration test.
import { spawn } from "node:child_process";
import {
  mkdtempSync,
  writeFileSync,
  readFileSync,
  existsSync,
  renameSync,
  mkdirSync,
  rmSync,
} from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { setTimeout as wait } from "node:timers/promises";
import assert from "node:assert/strict";

const [browser, origin, one, many, height, target] = process.argv.slice(2);
assert.match(origin, /^http:\/\/127\.0\.0\.1:\d+$/);
const tmp = mkdtempSync(join(tmpdir(), "borg-explorer-"));
const out = process.env.BORG_TEST_OUTPUT || tmp;
mkdirSync(out, { recursive: true });
const chrome = spawn(
  browser,
  [
    "--headless",
    "--remote-debugging-pipe",
    "--user-data-dir=" + tmp,
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-default-apps",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-gpu",
    "--hide-scrollbars",
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe", "pipe", "pipe"] },
);
const client = new Map(),
  errors = [],
  requests = [];
let id = 0,
  sessionId,
  input = "";
chrome.stdio[4].setEncoding("utf8");
chrome.stdio[4].on("data", (chunk) => {
  input += chunk;
  const parts = input.split("\0");
  input = parts.pop();
  for (const message of parts) {
    const r = JSON.parse(message);
    if (r.id !== undefined) {
      client.get(r.id)?.(r);
      client.delete(r.id);
    }
    if (r.method === "Runtime.exceptionThrown")
      errors.push(r.params.exceptionDetails.exception?.description);
    if (r.method === "Network.requestWillBeSent")
      requests.push(r.params.request);
    if (
      r.method === "Network.responseReceived" &&
      r.params.response.status === 429
    )
      errors.push("gateway rate limited " + r.params.response.url);
  }
});
let stderr = "";
chrome.stderr.on("data", (chunk) => {
  stderr = (stderr + chunk).slice(-1000);
});
function call(method, params = {}) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(Error(method + " timeout " + stderr)),
      20000,
    );
    client.set(++id, (r) => {
      clearTimeout(timer);
      if (r.error) reject(Error(JSON.stringify(r.error)));
      else resolve(r.result);
    });
    chrome.stdio[3].write(
      JSON.stringify({ id, method, params, sessionId }) + "\0",
    );
  });
}
async function key(key, code, windowsVirtualKeyCode, text = "") {
  const event = { key, code, windowsVirtualKeyCode };
  await call("Input.dispatchKeyEvent", { ...event, type: "keyDown", text });
  await call("Input.dispatchKeyEvent", { ...event, type: "keyUp" });
}
async function run(expression) {
  const v = await call("Runtime.evaluate", {
    expression,
    returnByValue: true,
    awaitPromise: true,
  });
  if (v.exceptionDetails)
    throw Error(
      v.exceptionDetails.exception?.description || v.exceptionDetails.text,
    );
  return v.result.value;
}
const size = (width, height) =>
  call("Emulation.setDeviceMetricsOverride", {
    width,
    height,
    deviceScaleFactor: 1,
    mobile: width < 600,
  });
async function until(check) {
  for (let i = 0; i < 150; i++) {
    if (await run("Boolean(" + check + ")")) return;
    await wait(60);
  }
  throw Error(
    check +
      " " +
      JSON.stringify(
        await run("[location.pathname,document.body.innerText.slice(0,500)]"),
      ) +
      " " +
      errors.join(","),
  );
}
async function snap(name) {
  await run(
    "document.fonts.ready.then(()=>Promise.all([...document.images].filter(x=>x.offsetWidth).map(x=>x.decode()))).then(()=>true)",
  );
  await run(
    "new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))",
  );
  const { data } = await call("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(out, name + ".png"), Buffer.from(data, "base64"));
}
// Info: (20261220 - Luphia) Pace navigation and mutations under the public gateway’s per-client request budget.
async function go(path, css) {
  await wait(350);
  await run(`nav(${JSON.stringify(path)})`);
  await until(`document.querySelector("${css}")`);
}
async function widths(name) {
  for (const w of [1440, 1024, 871, 870, 390, 320]) {
    await size(w, w >= 870 ? 1000 : 900);
    const extra = await run("document.documentElement.scrollWidth-innerWidth");
    if (extra > 1)
      assert.fail(
        JSON.stringify([
          "overflow",
          name,
          w,
          extra,
          await run(
            "Array.from(document.querySelectorAll('body *')).filter(e=>e.getBoundingClientRect().right>innerWidth+1&&!e.closest('.scroll')).slice(0,5).map(e=>e.tagName+'.'+e.className)",
          ),
        ]),
      );
    if ([1440, 390].includes(w)) await snap(name + w);
  }
  await size(1440, 1000);
}
const selector = "document.querySelector";
async function compare(items, expected) {
  await wait(300);
  const start = requests.length;
  await run(`(()=>{
    const data=new DataTransfer();
    for(const x of ${JSON.stringify(items)})data.items.add(new File(["Borg evidence "+x],"LOCAL-SECRET-"+x+".txt"));
    const drop=document.getElementById("vdrop");
    drop.dispatchEvent(new DragEvent("drop",{cancelable:true,dataTransfer:data}));
  })()`);
  await until(
    `document.querySelectorAll("#vmatch>div").length===${items.length}`,
  );
  const message = await run("document.querySelector('#vmatch').innerText");
  assert.match(message, expected);
  for (const r of requests.slice(start)) {
    assert.equal(r.method, "GET");
    assert.match(
      r.url.slice(origin.length),
      /^\/(api\/(status|borg\/identity|cert\/[0-9A-Z-]+|(raw\/)?block\/\d+)|verify\.js\?v=[\da-f]+)$/,
    );
    assert(!JSON.stringify(r).includes("LOCAL-SECRET"));
  }
}
async function pdf(name) {
  const file = join(
    out,
    await run("'BorgChain-'+location.pathname.split('/').pop()+'.pdf'"),
  );
  await run('document.getElementById("cert-pdf").click()');
  for (let i = 0; i < 160 && !existsSync(file); i++) await wait(60);
  assert(
    existsSync(file),
    String(await run("document.body.innerText.slice(-500)")),
  );
  assert.equal(readFileSync(file).subarray(0, 5).toString(), "%PDF-");
  renameSync(file, join(out, name + ".pdf"));
}
async function start() {
  const { targetId } = await call("Target.createTarget", {
    url: "about:blank",
  });
  sessionId = (await call("Target.attachToTarget", { targetId, flatten: true }))
    .sessionId;
  await call("Runtime.enable");
  await call("Network.enable");
  await call("Page.setDownloadBehavior", {
    behavior: "allow",
    downloadPath: out,
  });
  await size(1440, 1000);
  await call("Page.navigate", { url: origin + "/" });
  await until(
    `document.readyState==="complete" && document.querySelector(".vx-hero")`,
  );
  await run('store.set("lang","zh");lang="zh";applyI18n();route()');
  await until('document.querySelector(".vx-hero")');
  const fixture = JSON.parse(
    readFileSync(
      new URL("../../../fixtures/bolt-ledger.json", import.meta.url),
      "utf8",
    ),
  );
  assert(
    await run(
      `${JSON.stringify(fixture.vectors)}.every(m=>BorgLedger(m,m.seats) && !BorgLedger({...m,paid:String(BigInt(m.paid)+1n)},m.seats))`,
    ),
  );
  const sample = {
    ...fixture.vectors[0],
    opening: "1000",
    minted: "150",
    closing: "1090",
    burned: "60",
    penalties: "20",
    feeBurn: "8",
    protocolBurn: "30",
    otherBurn: "2",
    tips: "11",
    passes: "3",
    sponsored: "100",
    carried: "1",
    historyPaid: "99",
    carryOut: "2",
  };
  const seats = sample.seats.map((m, n) => ({
    ...m,
    tips: String(n ? 2 : 5),
    recipient: "0x" + String(n + 1).padStart(40, "0"),
  }));
  assert(
    await run(`((m,s,h) => BorgLedger(m,s,h) &&
    !BorgLedger(m,s,[]) && ["opening","minted","closing","burned","penalties","feeBurn","protocolBurn","otherBurn","tips","passes","sponsored","carried","historyPaid","carryOut"].every(k =>
    !BorgLedger({...m,[k]:String(BigInt(m[k])+1n)},s,h)))(${JSON.stringify(sample)},${JSON.stringify(seats)},["7","7","9"])`),
  );
  await widths("home");
  await key("/", "Slash", 191, "/");
  assert.equal(await run("document.activeElement.id"), "hq");
  await call("Input.insertText", { text: "cancel" });
  await key("Escape", "Escape", 27);
  assert.equal(await run("document.activeElement.value"), "");
  await call("Input.insertText", { text: String(height) });
  await key("Tab", "Tab", 9);
  assert(await run('document.activeElement.matches("#hs button")'));
  await key("Enter", "Enter", 13, "\r");
  await until(
    `location.pathname==="/block/${height}" && document.querySelector(".vx-table")`,
  );
  await key("/", "Slash", 191, "/");
  assert.equal(await run("document.activeElement.id"), "q");
  await key("Escape", "Escape", 27);
  assert.notEqual(await run("document.activeElement.id"), "q");
  await go("/block/" + height + "?size=10", ".vx-table tbody tr");
  assert.equal(
    await run('document.querySelectorAll(".vx-table tbody tr").length'),
    10,
  );
  await widths("block");
  await run('document.querySelector("#vx-jump a").click()');
  await until(
    'location.search.includes("page=2") && document.querySelector(".vx-table")',
  );
  await run("history.back()");
  await until(
    '!location.search.includes("page=") && document.querySelector(".vx-table")',
  );
  await go(
    "/address/" + target + "?direction=received&size=25",
    ".vx-table tbody tr",
  );
  await widths("address");
  await go("/transactions", ".vx-table");
  await go("/income", "#choose-epoch");
  await widths("income");
  await go("/network", ".bn-head");
  await go(
    "/network?tab=compute&input=1000&cached=500&output=250",
    "#cost-mix",
  );
  assert.equal(
    await run('document.querySelector(".bn-quotes strong").innerText'),
    "952",
  );
  assert.equal(
    await run(
      'document.querySelector("#bn-work div:nth-child(2) strong").innerText',
    ),
    "3,125",
  );
  assert.equal(
    await run(
      'document.querySelector("#bn-work div:nth-child(3) strong").innerText',
    ),
    "100,000",
  );
  const observed = await run(`(() => {
    const b=document.querySelector("#bn-export");
    b.closest("details").open=true;
    const data=JSON.parse(b.parentElement.querySelector("pre").textContent);
    b.click();
    return {data,digest:b.parentElement.querySelector(".bn-mono").textContent};
  })()`);
  const filename = join(
    out,
    "BorgChain-observation-" + observed.digest.slice(2, 18) + ".json",
  );
  for (let i = 0; i < 80 && !existsSync(filename); i++) await wait(60);
  assert.deepEqual(JSON.parse(readFileSync(filename, "utf8")), observed.data);
  await widths("compute");
  await run(
    'document.querySelector("#bn-export").closest("details").open=false',
  );
  assert(
    await run(`(() => {
    const f = document.querySelector("#cost-mix");
    f.elements.cached.value = "1001";
    f.elements.cached.dispatchEvent(new Event("input", {bubbles:true}));
    return !f.checkValidity() && document.querySelector("#bn-results").hidden;
  })()`),
  );
  const checks = await run(`(async () => {
    const data = await api("borg/capacity?input=1000&cached=500&output=250");
    const render = (overrides, model) => {
      const el = document.createElement("div");
      const q = new URLSearchParams(model ? {model} : {});
      BorgNetwork.compute(el, {...data,...overrides}, {L:z=>z, q, sample:false, nav:()=>{}, refresh:()=>{}});
      return el;
    };
    const none = render({quotes:[],benchmark:{state:"disabled"},usage:{state:"disabled"}});
    const removed = render({}, "unlisted");
    const stale = render({benchmark:{...data.benchmark,expiresAt:1}});
    const unpriced = render({quotes:data.quotes.map(q=>({...q,costMicro:"0",requests:null,tokens:null}))});
    return [!none.querySelector("#bn-export"),none.textContent.includes("尚未設定量測觀測者"),
      none.textContent.includes("索引未啟用"), !none.querySelector("#bn-results table"),
      removed.textContent.includes("此模型目前沒有公開報價"), !removed.querySelector("#bn-results table"),
      !stale.querySelector("#bn-work"),stale.textContent.includes("量測已過期"),
      stale.querySelector(".bn-estimate strong").textContent==="952",
      unpriced.querySelector(".bn-estimate strong").textContent==="—"];
  })()`);
  assert.deepEqual(checks, Array(10).fill(true));
  await run("window.realNow=Date.now;Date.now=()=>window.realNow()+301000");
  await until(
    '!document.querySelector("#bn-export") && document.querySelector(".bn-lead strong").textContent==="—"',
  );
  await run("Date.now=window.realNow");
  await go("/verify", "#cfind");
  await run(
    `document.querySelector("#ccode").value="${one.toLowerCase()}";document.querySelector("#cfind").requestSubmit()`,
  );
  await until(
    'document.querySelector(".cert-seal") && document.querySelector("#cert-qr canvas")',
  );
  await compare([0], /全部符合/);
  await compare([1], /雜湊不符/);
  await pdf("zh-single");
  await go("/cert/" + many, ".cert-seal");
  await compare([0, 0], /重複檔案/);
  await compare([0, 1], /尚缺 6/);
  await compare([7, 1, 0, 3, 5, 4, 2, 6], /全部符合/);
  await widths("cert");
  await pdf("zh-multiple");
  await run(
    'document.querySelector("#theme").click();document.querySelector("#lang").click()',
  );
  await until(
    'document.querySelector(".cert-seal") && document.querySelector("#cert-qr canvas")',
  );
  await pdf("en-multiple");
  await snap("light");
  await go("/cert/" + one, ".cert-seal");
  await pdf("en-single");
  // Info: (20261220 - Luphia) Exercise the HTTPS path offline using the same verified certificate and a reserved host.
  const httpsOrigin = "https://explorer.example.org";
  assert.equal(
    await run(
      `BorgCertificatePDF.target({origin:"${httpsOrigin}",code:"${one}"}).text`,
    ),
    httpsOrigin + "/cert/" + one,
  );
  assert(
    await run(`["http://explorer.example.org","https://localhost","https://[::1]","https://127.0.0.1",
    "https://192.168.24.5","https://node.internal"].every(origin =>
    !BorgCertificatePDF.target({origin,code:"${one}"}).url) && !BorgCertificatePDF.target({sample:true,origin:"${httpsOrigin}",code:"${one}"}).url`),
  );
  await run(`window.savedBuild=BorgCertificatePDF.build; BorgCertificatePDF.build=(c,...args)=>
    savedBuild({...c,origin:"${httpsOrigin}"},...args)`);
  await pdf("https-verification");
  await run("BorgCertificatePDF.build=savedBuild");
  // Info: (20261220 - Luphia) Mutations occur only in this disposable tab, after the original API responses.
  await run(`window.originalFetch=window.fetch;window.fetch=async (url,options)=>{
    if(window.damage==="offline"&&url.startsWith("/api/"))throw Error();
    const r=await originalFetch(url,options);
    if(!url.startsWith("/api/")||!window.damage)return r;
    const j=await r.json();
    if(window.damage==="wrongNetwork"&&url.startsWith("/api/borg/identity"))j.chainId+=1;
    if(window.damage==="root"&&url.startsWith("/api/raw/"))j.receipts=[];
    if(window.damage==="hash"&&url.startsWith("/api/block/"))j.hash="0x"+"00".repeat(32);
    if(window.damage==="code"&&url.startsWith("/api/cert/"))j.code="0000000000000000";
    if(window.damage==="contract"&&url==="/api/status")j.certificates.contract="0x"+"11".repeat(20);
    if(window.damage==="pending"&&url==="/api/status")j.finalized=0;
    return Response.json(j);
  }`);
  await run('damage="wrongNetwork";route()');
  await until(
    'document.querySelector("#net").textContent==="Unknown" && !document.querySelector("#net.pinned")',
  );
  await run('damage="offline";route()');
  await until(
    'document.querySelector("#net").textContent==="Offline" && !document.querySelector("#foot").textContent',
  );
  await run('damage="pending";route()');
  await until('document.querySelector(".seal-head.pending")');
  await snap("pending");
  await run('damage="";route()');
  await until('document.querySelector(".seal-head.verified")');
  for (const mode of ["root", "hash", "code", "contract", "offline"]) {
    await wait(750);
    await run(`damage="${mode}";document.querySelector("#cert-pdf").click()`);
    await until(
      '!document.querySelector("#cert-pdf") && document.querySelector("#recheck")',
    );
    assert(!(await run('!!document.querySelector(".cert-seal,#vfiles")')));
    await run('damage="";document.querySelector("#recheck").click()');
    await until('document.querySelector(".seal-head.verified")');
  }
  await go("/verify?mode=new", "#cnew");
  await go("/verify?mode=proof", "#vproof");
  await go("/ecosystem", ".vx-directory");
  await go("/", "#hs");
  await snap("home-en");
  const design = new URL(
    "../../../../docs/design/explorer-v2.html",
    import.meta.url,
  );
  await call("Page.navigate", { url: design.href + "#/network" });
  await until('document.querySelector("#nw-cc button")');
  assert.deepEqual(
    await run(`[blocks.length,addresses.length,transactions.length,new Set(transactions.map(t=>t.hash)).size,
    transactions.filter(t=>t.b===0).length,transactions.filter(t=>t.from===0).length,
    transactions.filter(t=>t.to===0).length]`),
    [24, 54, 2580, 2580, 90, 47, 50],
  );
  await run('document.querySelector("#bn-spin").click()');
  await widths("globe");
  await run(
    'document.querySelector("#bn-region").value="TW";document.querySelector("#bn-region").dispatchEvent(new Event("input"));document.querySelector("[data-code=TW]").click()',
  );
  assert.match(
    await run('document.querySelector("#bn-result").textContent'),
    /臺灣.*35/,
  );
  assert.equal(
    await run('document.querySelectorAll("#nw-list tbody tr").length'),
    20,
  );
  await run('document.querySelector("#bn-next").click()');
  assert.equal(
    await run('document.querySelectorAll("#nw-list tbody tr").length'),
    15,
  );
  await run('document.querySelector(".bn-tabs a:last-child").click()');
  await until('document.querySelector("#cost-mix")');
  await run(
    'const f=document.querySelector("#cost-mix");f.elements.cached.value="500";f.requestSubmit()',
  );
  assert.equal(
    await run('document.querySelector(".bn-quotes strong").innerText'),
    "952",
  );
  await widths("estimate");
  await run('document.querySelector("#bn-measured").scrollIntoView()');
  await snap("benchmark");
  await run("window.scrollTo(0,0)");
  await run("light=true;en=true;render()");
  await snap("estimate-light");
  await run('navigate("/network")');
  await snap("globe-light");
  await run('navigate("/ecosystem")');
  assert(await run(`!!document.querySelector('a[href="#/network"]')`));
  await run("go(0)");
  await size(390, 850);
  await snap("mock-home");
  assert.deepEqual(errors, []);
  console.log("Browser checks passed", requests.length, "requests", out);
}
try {
  await start();
} finally {
  chrome.kill();
  await new Promise((resolve) => chrome.once("exit", resolve));
  rmSync(tmp, { recursive: true, force: true, maxRetries: 3 });
}
