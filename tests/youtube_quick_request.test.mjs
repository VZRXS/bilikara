import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import { createHash } from "node:crypto";
import { publicRemoteProjectionSource, sourceIndex } from "./frontend_contract_support.mjs";

const source = readFileSync(new URL("../static/remote-transport-client.js", import.meta.url), "utf8");
const { languages } = JSON.parse(readFileSync(new URL("../static/i18n.json", import.meta.url), "utf8"));
const context = vm.createContext({ URL, state: { translate: key => languages.en[key] } });
vm.runInContext(publicRemoteProjectionSource(source), context);
vm.runInContext(source.slice(sourceIndex(source, "  function youtubeVideoId("), sourceIndex(source, "  function publicSearchItem(")), context);

test("the two embedded EJS assets match the pinned upstream release", () => {
  for (const [name, hash] of [
    ["lib", "c55987fe697e5b9ee18830163f7af85327e9bb5c3e674b969d38c8d205eaa577"],
    ["core", "18da6ce0758b416e7ae645084f4f8801f9f9d59d6c477c05eaa0ff94ebd8cc00"],
  ]) {
    const vendored = readFileSync(new URL(`../rust-runtime/vendor/yt-dlp-ejs/yt.solver.${name}.min.js`, import.meta.url), "utf8");
    assert.ok(vendored.endsWith("\n"));
    const upstream = vendored.replace(/\r\n/g, "\n").slice(0, -1);
    assert.equal(createHash("sha256").update(upstream).digest("hex"), hash);
  }
});

test("public Remote sends one source-scoped video identity and strips playlist parameters", () => {
  assert.equal(context.catalogId("https://www.youtube.com/watch?v=YE7VzlLtp-4&list=RDxyz&radio=1&t=3"), "youtube:YE7VzlLtp-4");
  assert.equal(context.catalogId("https://m.youtube.com/watch?v=YE7VzlLtp-4"), "youtube:YE7VzlLtp-4");
  assert.equal(context.catalogId("BV1ab411c7mD", 2), "BV1ab411c7mD_p2");
  for (const input of ["https://youtu.be/YE7VzlLtp-4", "https://www.youtube.com/shorts/YE7VzlLtp-4", "分享视频\nhttps://youtu.be/YE7VzlLtp-4?si=abc"]) {
    assert.equal(context.catalogId(input), "youtube:YE7VzlLtp-4");
  }
  for (const url of ["https://www.youtube.com/playlist?list=RDx", "https://u@www.youtube.com/watch?v=YE7VzlLtp-4", "https://www.youtube.com/watch?v=YE7VzlLtp-4&v=abcdefghijk"]) {
    assert.throws(() => context.catalogId(url), /YouTube/);
  }
});

test("public Remote input parsing matches the shared Rust fixtures", () => {
  const cases = JSON.parse(readFileSync(new URL("fixtures/youtube_inputs.json", import.meta.url), "utf8"));
  for (const row of cases) {
    if (row.error) assert.throws(() => context.youtubeVideoId(row.input), /YouTube/, row.input);
    else assert.equal(context.youtubeVideoId(row.input), row.video_id, row.input);
    if (row.video_id) {
      assert.equal(context.catalogId(row.input), `youtube:${row.video_id}`, row.input);
      assert.throws(() => context.catalogId(row.input, 2), /YouTube/);
    }
  }
});

test("public queue and history retain YouTube links without inventing Bilibili IDs", () => {
  const source = { provider: "youtube", video_id: "YE7VzlLtp-4" };
  for (const adapt of [context.localItem, context.localHistoryItem]) {
    const item = adapt({media_source: source, bvid: "", page: 1, cache_status: "ready"});
    assert.equal(item.original_url, "https://www.youtube.com/watch?v=YE7VzlLtp-4");
    assert.equal(item.resolved_url, item.original_url);
    assert.equal(item.bvid, "");
    if (adapt === context.localItem) assert.equal(item.audio_variants[0].label, "Main");
  }
  assert.equal(context.itemUrl({bvid:"BV1ab411c7mD", page:2}), "https://www.bilibili.com/video/BV1ab411c7mD?p=2");
});
