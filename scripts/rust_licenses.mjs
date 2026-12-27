// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// The licenses of the Rust crates inside the packages, as one text file for all six of them.
//   node scripts/rust_licenses.mjs          writes third_party/rust-crates-LICENSES.txt
//   node scripts/rust_licenses.mjs --check  fails when it does not fit the lockfiles any more
// Only crates that end up in a package are named: no build scripts, macros, tests or other platforms.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
export const output = "third_party/rust-crates-LICENSES.txt";
const TARGETS = ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc", "x86_64-apple-darwin", "aarch64-apple-darwin",
  "aarch64-linux-android", "aarch64-apple-ios"];
const PRODUCTS = [["src-tauri", []], ["rust-runtime", ["--features", "native-host"]]];
// Crates published without the text of their license; it comes from their repository.
const SUPPLIED = [[/^(objc2.*|block2|dispatch2)$/, "objc2"], [/^rquickjs/, "rquickjs"], [/^webview2-com/, "webview2-com"],
  [/^alloc-stdlib$/, "alloc-stdlib"], [/^clipboard-win$/, "clipboard-win"], [/^selectors$/, "selectors"]];

const read = file => fs.readFileSync(path.join(root, file), "utf8").replace(/\r\n/g, "\n");
/** What the file was made from. A new lockfile needs a new file, even if no crate was added. */
export const lockDigest = () => PRODUCTS.map(([crate]) =>
  `${crate}/Cargo.lock sha256 ${createHash("sha256").update(read(`${crate}/Cargo.lock`)).digest("hex")}`).join("\n");

function packages() {
  const found = new Map();
  for (const [crate, features] of PRODUCTS) for (const target of TARGETS) {
    const data = JSON.parse(execFileSync("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", target,
      "--manifest-path", path.join(root, crate, "Cargo.toml"), ...features], { maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] }));
    const nodes = new Map(data.resolve.nodes.map(node => [node.id, node])), all = new Map(data.packages.map(item => [item.id, item]));
    const seen = new Set(), waiting = [data.resolve.root];
    while (waiting.length) {
      const id = waiting.pop();
      if (seen.has(id)) continue;
      seen.add(id);
      if (all.get(id).source) found.set(`${all.get(id).name} ${all.get(id).version}`, all.get(id));
      for (const dependency of nodes.get(id).deps) {
        const inside = dependency.dep_kinds.some(kind => kind.kind === null);
        if (inside && !all.get(dependency.pkg).targets.every(item => item.kind.includes("proc-macro"))) waiting.push(dependency.pkg);
      }
    }
  }
  return [...found].sort(([a], [b]) => a < b ? -1 : 1).map(([, item]) => item);
}

/** Of a choice of licenses the texts of one are enough: MIT with its copyright line, else what the crate brings. */
export function chosen(expression, files) {
  const mit = files.filter(name => /mit/i.test(name));
  const free = /(^|[^-\w])MIT($|[^-\w])/.test(expression) && !/\bAND\b/.test(expression);
  return free && mit.length ? [...mit, ...files.filter(name => /^(notice|copyright)/i.test(name))] : files;
}

export function build() {
  const texts = new Map(), named = [], missing = [];
  for (const item of packages()) {
    const directory = path.dirname(item.manifest_path), key = `${item.name} ${item.version}`;
    const files = fs.readdirSync(directory).filter(name => /^(licen[sc]e|copying|copyright|notice|unlicense)/i.test(name)
      && fs.statSync(path.join(directory, name)).isFile()).sort();
    let sources = chosen(item.license || "", files).map(name => fs.readFileSync(path.join(directory, name), "utf8"));
    const supplied = SUPPLIED.find(([pattern]) => pattern.test(item.name));
    if (!sources.length && supplied) sources = [read(`third_party/rust-crates/${supplied[1]}.txt`)];
    // The Apache text itself names nobody; the one of the repository serves every crate that offers it.
    if (!sources.length && /Apache-2\.0/.test(item.license || "") && !/\bAND\b/.test(item.license)) sources = [read("LICENSE")];
    if (!sources.length) missing.push(`${key} (${item.license || "no license named"}) ${item.repository || ""}`);
    named.push(`${key} | ${item.license} | ${item.repository || item.homepage || ""}`);
    for (const source of sources) {
      const text = source.replace(/\r\n/g, "\n").replace(/[ \t]+$/gm, "").trim();
      texts.set(text, [...texts.get(text) || [], key]);
    }
  }
  if (missing.length) throw new Error(`No license text; add it to third_party/rust-crates and to SUPPLIED:\n${missing.join("\n")}`);
  const line = "=".repeat(80);
  return `Licenses of the Rust crates in the bilikara packages\n\nMade by scripts/rust_licenses.mjs from:\n${lockDigest()}\n\n`
    + `The packages of the six platforms contain these crates or a part of them. Where a crate offers a choice of\nlicenses, one of them stands here.\n\n${named.join("\n")}\n`
    + [...texts].sort(([, a], [, b]) => a[0] < b[0] ? -1 : 1).map(([text, users]) => `\n${line}\n${[...new Set(users)].join(", ")}\n${line}\n\n${text}\n`).join("");
}

export function check() {
  const file = read(output);
  if (!file.includes(lockDigest())) throw new Error(`${output} belongs to other lockfiles. Run: node scripts/rust_licenses.mjs`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv[2] === "--check") check();
  else fs.writeFileSync(path.join(root, output), build());
}
