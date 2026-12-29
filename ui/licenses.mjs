// 產生 THIRD-PARTY-LICENSES.txt：列出編進執行檔的套件與授權全文。
// 套件更新後要重新執行 `npm run licenses`，內容不會自動跟著變。
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ui = dirname(fileURLToPath(import.meta.url));
const root = join(ui, "..");
const TARGETS = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin"];
const FILE = /^(licen[sc]e|copying|notice|unlicense|copyright)/i;

const clean = (text) => text.replace(/\r\n?/g, "\n").replace(/[ \t]+$/gm, "").replace(/^\n+|\n+$/g, "");
const read = (path) => clean(readFileSync(path, "utf8"));
const template = read(join(root, "LICENSE")).replace(/^Copyright.*$/m, "@@");

function files(dir) {
  return readdirSync(dir)
    .filter((name) => FILE.test(name) && statSync(join(dir, name)).isFile())
    .sort();
}

/** 可以擇一時採用 MIT，只附那一份；其餘情況全部附上。 */
function texts(dir, license, holders) {
  const choice = /\bAND\b/.test(license) ? [] : license.split(/\s+OR\s+|\//).map((x) => x.trim());
  const found = files(dir);
  const mit = found.filter((name) => /mit/i.test(name));
  if (choice.includes("MIT") && mit.length) return mit.map((name) => read(join(dir, name)));
  if (found.length) return found.map((name) => read(join(dir, name)));
  // 有些套件發布時沒有附上授權檔。
  if (choice.includes("MIT")) return [template.replace("@@", `Copyright (c) ${holders}`)];
  return [];
}

function rust() {
  const all = new Map();
  for (const target of TARGETS) {
    const args = ["metadata", "--format-version", "1", "--locked", "--filter-platform", target];
    const meta = JSON.parse(execFileSync("cargo", args, { cwd: root, maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] }));
    const packages = new Map(meta.packages.map((p) => [p.id, p]));
    const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
    const queue = meta.workspace_members.slice();
    const seen = new Set(queue);
    while (queue.length) {
      const id = queue.pop();
      const p = packages.get(id);
      if (p.source) all.set(id, p);
      for (const dep of nodes.get(id).deps) {
        // 只用於編譯或測試的套件不會進到執行檔。
        if (seen.has(dep.pkg) || !dep.dep_kinds.some((k) => k.kind === null)) continue;
        seen.add(dep.pkg);
        queue.push(dep.pkg);
      }
    }
  }
  return [...all.values()].map((p) => {
    const holders = p.authors.map((a) => a.replace(/\s*<.*>/, "")).join(", ") || `${p.name} contributors`;
    return {
      name: p.name,
      version: p.version,
      license: p.license ?? "",
      url: `https://crates.io/crates/${p.name}/${p.version}`,
      texts: texts(dirname(p.manifest_path), p.license ?? "", holders),
    };
  });
}

function npm() {
  const lock = JSON.parse(readFileSync(join(ui, "package-lock.json"), "utf8")).packages;
  return Object.entries(lock)
    .filter(([path, p]) => path && !p.dev)
    .map(([path, p]) => {
      const name = path.split("node_modules/").pop();
      const dir = join(ui, path);
      if (!existsSync(dir)) throw new Error(`找不到 ${name}，請先執行 npm install`);
      return {
        name,
        version: p.version,
        license: p.license ?? "",
        url: `https://www.npmjs.com/package/${name}/v/${p.version}`,
        texts: texts(dir, p.license ?? "", `${name} contributors`),
      };
    });
}

const order = (a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : a.version < b.version ? -1 : 1);
const list = [...rust().sort(order), ...npm().sort(order)];
// 由 webview2-com-sys 靜態連結進 Windows 版，但那個套件沒有附上微軟的授權。
list.push({
  name: "Microsoft WebView2 SDK",
  version: "(WebView2Loader)",
  license: "BSD-3-Clause",
  url: "https://www.nuget.org/packages/Microsoft.Web.WebView2",
  texts: [read(join(ui, "webview2-license.txt"))],
});
list.push({
  name: "Agent 圖示",
  version: "(Lobe Icons、oh-my-pi)",
  license: "MIT",
  url: "https://github.com/D1074181045/SkillScope/blob/main/ui/src/agents/NOTICE.md",
  texts: [read(join(ui, "src/agents/NOTICE.md"))],
});

// 沒有附全文時借用另一個套件的：MPL-2.0 的內容不含作者，alloc-stdlib 則與 alloc-no-stdlib 同一個儲存庫。
const SAME = { selectors: "cssparser", "alloc-stdlib": "alloc-no-stdlib" };
for (const p of list.filter((p) => !p.texts.length)) {
  const same = list.find((q) => q.name === SAME[p.name] && q.license === p.license && q.texts.length);
  if (!same) throw new Error(`${p.name} ${p.version}（${p.license}）沒有附授權全文，請在 licenses.mjs 補上`);
  p.texts = same.texts;
}

const groups = new Map();
for (const p of list) {
  for (const text of p.texts) {
    const key = text.replace(/\s+/g, " ");
    if (!groups.has(key)) groups.set(key, { text, names: [] });
    groups.get(key).names.push(`${p.name} ${p.version}`);
  }
}

const line = "=".repeat(80);
const out = [
  "SkillScope 使用的第三方套件與授權",
  "",
  "SkillScope 本身採 MIT 授權，見 LICENSE。以下套件屬於各自的作者。",
  "可以擇一的授權採用 MIT。原始碼可從各套件的網址取得，SkillScope 沒有修改它們。",
  "",
  ...list.map((p) => `- ${p.name} ${p.version} | ${p.license} | ${p.url}`),
];
for (const { text, names } of groups.values()) out.push("", line, names.join(", "), line, "", text);
writeFileSync(join(root, "THIRD-PARTY-LICENSES.txt"), `${out.join("\n")}\n`);
console.log(`${list.length} 個套件，${groups.size} 份授權`);
