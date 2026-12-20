// Info: (20261220 - Luphia) Cross-check saved PDFs against the issued fixture and an independent QR reader.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import "../../node/src/explorer/verify.js";

const require = createRequire(import.meta.url);
const jsQR = require("jsqr");
const { PNG } = require("pngjs");
const V = globalThis.BorgChainVerify;
const dir = process.argv[2];
assert(dir, "Pass the output directory of the explorer_v2 browser test");
const issuer = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
const options = { maxBuffer: 12 * 1024 * 1024, timeout: 15000 };

function fixture(count) {
  const files = Array.from({ length: count }, (_, index) => {
    const contents = Buffer.from("Borg evidence " + index);
    return {
      size: contents.length,
      keccak256: V.toHex(V.keccak256(contents)),
      sha256: "0x" + createHash("sha256").update(contents).digest("hex"),
    };
  });
  const { root } = V.certTree(files);
  const salt = "0x" + Buffer.alloc(32, count).toString("hex");
  const code = V.formatCode(V.encodeCode(V.certCode(root, issuer, salt)));
  return { files, root, code };
}

function check(name, count, https = false) {
  const path = resolve(dir, name + ".pdf");
  const { files, root, code } = fixture(count);
  const text = execFileSync(
    "pdftotext",
    ["-layout", path, "-"],
    options,
  ).toString();
  assert(!text.includes("LOCAL-SECRET"), name);
  const pages = text.split("\f").filter((s) => s.trim());
  assert.equal(pages.length, count === 1 ? 1 : 1 + Math.ceil(count / 7), name);
  for (const [index, page] of pages.entries()) {
    assert(page.includes(code), name);
    assert(page.includes(index + 1 + " / " + pages.length), name);
  }
  assert(pages[0].includes(root) && pages[0].includes(issuer), name);
  for (const [index, item] of files.entries()) {
    const page = pages[count === 1 ? 0 : 1 + Math.floor(index / 7)];
    for (const hash of [item.keccak256, item.sha256]) {
      assert(page.includes(hash), name + " file " + index);
      assert.equal(text.split(hash).length, 2, name + " repeated fingerprint");
    }
  }

  const image = execFileSync(
    "pdftoppm",
    ["-r", "120", "-png", "-singlefile", path],
    options,
  );
  const { data, width, height } = PNG.sync.read(image);
  const result = jsQR(new Uint8ClampedArray(data), width, height);
  const payload = https
    ? "https://explorer.example.org/cert/" + code
    : ["BorgChain", "Chain 28221", code, "Root " + root].join("\n");
  assert.equal(result?.data, payload, name);
  const links =
    execFileSync("pdfinfo", ["-url", path], options)
      .toString()
      .match(/https?:\/\/\S+/g) || [];
  assert.deepEqual(links, https ? [payload] : [], name);
  console.log(
    name,
    pages.length,
    "pages,",
    files.length * 2,
    "fingerprints, root, code and QR verified",
  );
}

for (const lang of ["zh", "en"]) {
  check(lang + "-single", 1);
  check(lang + "-multiple", 8);
}
check("https-verification", 1, true);
