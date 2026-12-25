import { readSourceText as readFileSync } from './frontend_contract_support.mjs';
// Existing frontend checks transferred to node:test; no Python execution.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import path from 'node:path';
import { root, runNative } from './desktop_construction_support.mjs';
const ROOT = root;
import { contains, hasContent, sourceIndex } from './frontend_contract_support.mjs';
async function checked(program, args, cwd) { const result = await runNative(program, args, process.env, 120000, cwd); assert.equal(result.status, 0, result.stdout + result.stderr); return result; }
const RemoteSearchExpansionTest = {
async setUpClass() {
let source;
this.node = process.execPath;
if ((!this.node)) {
throw (() => { throw new Error("node is unavailable"); })();
}
source = readFileSync(path.join(path.join(ROOT, "static"), "remote.js"), "utf8");
this.size_tier_source = source.slice(sourceIndex(source, "function syncRemoteRequestPanelSizeTier("), sourceIndex(source, "function syncRemoteSearchModeSelection("));
this.search_source = source.slice(sourceIndex(source, "const canonicalBilikaraSearch ="), sourceIndex(source, "function d1BrowseTitle("));
this.hide_pager_source = source.slice(sourceIndex(source, "function hideRemoteResultPager("), sourceIndex(source, "function renderSearchResultPage("));
this.form_handlers = source.slice(sourceIndex(source, "elements.sharedSearchQuery?.addEventListener(\"input\""), sourceIndex(source, "elements.sharedSearchResults?.addEventListener(\"click\""));
},
async run_node(body) {
let completed, script;
script = (`
const searchResultItemByElement = new WeakMap();
const remoteResultPagers = new WeakMap();
const window = {}; // Optional field presentation runs in the installed browser test.
` + String(this.hide_pager_source) + `

function mockElement(id) {
  const listeners = new Map();
  return {
    id, value: "", disabled: false, innerHTML: "", children: [],
    classList: {
      values: new Set(["hidden"]),
      add(...names) { names.forEach((name) => this.values.add(name)); },
      remove(...names) { names.forEach((name) => this.values.delete(name)); },
      contains(name) { return this.values.has(name); },
      toggle(name, force) {
        if (force === undefined ? !this.values.has(name) : force) this.values.add(name);
        else this.values.delete(name);
      },
    },
    addEventListener(name, callback) {
      const current = listeners.get(name) || [];
      current.push(callback);
      listeners.set(name, current);
    },
    async dispatch(name) {
      const event = { preventDefault() {}, target: this };
      for (const callback of listeners.get(name) || []) await callback(event);
    },
    setAttribute(name, value) { this[name] = String(value); },
    removeAttribute(name) { delete this[name]; },
  };
}

const elements = {
  sharedSearchQuery: mockElement("shared-search-query"),
  sharedSearchResults: mockElement("shared-search-results"),
  sharedSearchButton: mockElement("shared-search-button"),
  sharedSearchMessage: mockElement("shared-search-message"),
  sharedSearchForm: mockElement("shared-search-form"),
};

function t(key, params) { return params?.count === undefined ? key : \`\${key}:\${params.count}\`; }
function setSharedSearchMessage(message, isError) {
  elements.sharedSearchMessage.textContent = message;
  elements.sharedSearchMessage.isError = Boolean(isError);
}
function renderSharedSearchResults(items) {
  elements.sharedSearchResults.children = items.length ? items.map((item) => {
    const row = { view: "compact" };
    searchResultItemByElement.set(row, item);
    return row;
  }) : [{ className: "search-empty", textContent: t("search.sharedNoResults") }];
  elements.sharedSearchResults.classList.remove("hidden");
}

function renderSearchResultItems(container, items, text) {
  container.children = items.length ? items : [{ className: "search-empty", textContent: text }];
  container.classList.remove("hidden");
}

const requests = [];
const resolvers = new Map();
function searchCatalog(query) {
  requests.push(query);
  return new Promise((resolve, reject) => resolvers.set(query, { resolve, reject }));
}

` + String(this.size_tier_source) + `
` + String(this.search_source) + `
` + String(this.form_handlers) + `

(async () => {
  ` + String(body) + `
})().catch((error) => { console.error(error); process.exit(1); });
`);
completed = (await runNative(this.node, ["-e", script], process.env, 10 * 1000, root));
assert.deepEqual(completed.status, 0, completed.stderr);
return JSON.parse(completed.stdout);
},
async test_shared_search_has_one_live_owner_and_one_network_request() {
let result;
result = (await this.run_node(`
const item1 = { bvid: "BV1", title: "anime 1" };
const item2 = { bvid: "BV2", title: "anime 2" };
elements.sharedSearchQuery.value = "anime";
await elements.sharedSearchQuery.dispatch("input");
const searchPromise = elements.sharedSearchForm.dispatch("submit");
await elements.sharedSearchForm.dispatch("submit"); // Duplicate while pending must not read again.
resolvers.get("anime").resolve({items:[item1, item2]});
await searchPromise;
console.log(JSON.stringify({
  requests,
  canonicalQuery: canonicalBilikaraSearch.query,
  inputQuery: elements.sharedSearchQuery.value,
  resultCount: elements.sharedSearchResults.children.length,
  firstRowMatches: searchResultItemByElement.get(elements.sharedSearchResults.children[0]) === item1,
  buttonDisabled: elements.sharedSearchButton.disabled,
}));
`));
assert.deepEqual(result["requests"], ["anime"]);
assert.deepEqual(result["canonicalQuery"], "anime");
assert.deepEqual(result["inputQuery"], "anime");
assert.deepEqual(result["resultCount"], 2);
assert.ok(hasContent(result["firstRowMatches"]));
assert.ok(!hasContent(result["buttonDisabled"]));
},
async test_no_results_appear_only_after_pending_request_resolves_empty() {
let result;
result = (await this.run_node(`
elements.sharedSearchQuery.value = "anime";
const searchPromise = elements.sharedSearchForm.dispatch("submit");
const pending = {
  message: elements.sharedSearchMessage.textContent,
  emptyRows: elements.sharedSearchResults.children.filter((row) => row.className === "search-empty").length,
  hidden: elements.sharedSearchResults.classList.contains("hidden"),
};
resolvers.get("anime").resolve({items:[]});
await searchPromise;
console.log(JSON.stringify({
  pending,
  settled: {
    message: elements.sharedSearchMessage.textContent,
    emptyRows: elements.sharedSearchResults.children.filter((row) => row.className === "search-empty").length,
    emptyText: elements.sharedSearchResults.children[0]?.textContent,
  },
}));
`));
assert.deepEqual(result["pending"]["message"], "search.sharedSearching");
assert.deepEqual(result["pending"]["emptyRows"], 0);
assert.ok(hasContent(result["pending"]["hidden"]));
assert.deepEqual(result["settled"]["message"], "search.sharedNoResults");
assert.deepEqual(result["settled"]["emptyRows"], 1);
assert.deepEqual(result["settled"]["emptyText"], "search.sharedNoResults");
},
async test_stale_request_completion_does_not_overwrite_newer_state() {
let result;
result = (await this.run_node(`
const itemA = { bvid: "A" };
const itemB = { bvid: "B" };
elements.sharedSearchQuery.value = "query A";
const requestA = elements.sharedSearchForm.dispatch("submit");
elements.sharedSearchQuery.value = "query B";
const requestB = elements.sharedSearchForm.dispatch("submit");
resolvers.get("query B").resolve({items:[itemB]});
await requestB;
resolvers.get("query A").resolve({items:[itemA]});
await requestA;
console.log(JSON.stringify({
  canonicalQuery: canonicalBilikaraSearch.query,
  itemBvid: canonicalBilikaraSearch.items[0]?.bvid,
  inputQuery: elements.sharedSearchQuery.value,
  requestCount: requests.length,
}));
`));
assert.deepEqual(result["canonicalQuery"], "query B");
assert.deepEqual(result["itemBvid"], "B");
assert.deepEqual(result["inputQuery"], "query B");
assert.deepEqual(result["requestCount"], 2);
},
async test_failed_search_says_so_instead_of_reporting_no_results() {
let result;
result = (await this.run_node(`
const errors = [];
globalThis.setAppMessage = (message, isError) => errors.push([message, isError]);
elements.sharedSearchQuery.value = "anime";
const first = elements.sharedSearchForm.dispatch("submit");
resolvers.get("anime").resolve({items:[{ bvid: "BV1" }], has_more: true, matched_count: 99});
await first;
elements.sharedSearchQuery.value = "offline";
const second = elements.sharedSearchForm.dispatch("submit");
resolvers.get("offline").reject(new Error("catalog unavailable"));
await second;
console.log(JSON.stringify({
  errors,
  shown: elements.sharedSearchResults.classList.contains("hidden") ? null : elements.sharedSearchResults.children.map((row) => row.textContent),
  data: canonicalBilikaraSearch.data,
  inputQuery: elements.sharedSearchQuery.value,
  buttonDisabled: elements.sharedSearchButton.disabled,
}));
`));
assert.deepEqual(result, {errors: [["catalog unavailable", true]], shown: ["search.loadFailed"], data: null, inputQuery: "offline", buttonDisabled: false});
}
};
test("RemoteSearchExpansionTest.test_shared_search_has_one_live_owner_and_one_network_request", async () => { const instance = Object.create(RemoteSearchExpansionTest); await instance.setUpClass(); await instance.test_shared_search_has_one_live_owner_and_one_network_request(); });
test("RemoteSearchExpansionTest.test_no_results_appear_only_after_pending_request_resolves_empty", async () => { const instance = Object.create(RemoteSearchExpansionTest); await instance.setUpClass(); await instance.test_no_results_appear_only_after_pending_request_resolves_empty(); });
test("RemoteSearchExpansionTest.test_failed_search_says_so_instead_of_reporting_no_results", async () => { const instance = Object.create(RemoteSearchExpansionTest); await instance.setUpClass(); await instance.test_failed_search_says_so_instead_of_reporting_no_results(); });
test("RemoteSearchExpansionTest.test_stale_request_completion_does_not_overwrite_newer_state", async () => { const instance = Object.create(RemoteSearchExpansionTest); await instance.setUpClass(); await instance.test_stale_request_completion_does_not_overwrite_newer_state(); });
