// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function (root) {
  "use strict";
  const files = root.BilikaraLocalVideoFiles;
  const base = "/api/local-videos/";
  const node = (tag, className, text) => {
    const element = document.createElement(tag);
    element.className = className;
    if (text) element.textContent = text;
    return element;
  };
  const button = (className, text) => {
    const element = node("button", className, text);
    element.type = "button";
    return element;
  };
  const drawings = {
    computer:'<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>',
    phone:'<rect x="6" y="2" width="12" height="20" rx="2"/><path d="M11 19h2"/>',
    tablet:'<rect x="4" y="2" width="16" height="20" rx="2"/><path d="M11 19h2"/>',
    folder:'<path d="M3 7V5a1 1 0 0 1 1-1h6l2 3h8a1 1 0 0 1 1 1v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>',
    video:'<rect x="2" y="4" width="20" height="16" rx="2"/><path d="M7 4v16M17 4v16M2 9h5m10 0h5M2 15h5m10 0h5"/>',
  };
  function icon(kind) {
    const span = node("span", "local-video-icon");
    span.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">'
      + (drawings[kind] || drawings.video) + "</svg>";
    return span;
  }
  const playbackHints = new Map([
    ["device", "hint.device"], ["host", "hint.host"], ["cast", "hint.cast"]
  ]);
  const failures = {
    offline:"localVideo.offline", interrupted:"localVideo.interrupted", cancelled:"localVideo.cancelled",
    unsupported:"localVideo.unsupported", storage:"cache.reason.storage", file_gone:"localVideo.fileGone",
    not_found:"localVideo.notFound", transfer_disabled:"localVideo.disabled", too_many_files:"localVideo.limit",
    no_files:"localVideo.empty", permission:"localVideo.permission", unavailable:"localVideo.unavailable",
    block_refused:"localVideo.refused", library_changed:"localVideo.changed", wrong_file:"localVideo.wrongFile",
    overlap:"localVideo.reason.overlap", missing_component:"localVideo.reason.missing_component",
    possible_original:"localVideo.saveUnchecked", busy:"display.reason.busy", no_space:"cache.reason.storage",
    invalid_file:"localVideo.invalid", invalid_block:"localVideo.refused",
  };
  function reason(t, code, device) {
    return t(failures[code] || "error.requestFailed", {device:device || t("localVideo.source")});
  }
  function status(item, t) {
    const local = item?.local_video;
    if (!local || item.cache_status === "ready" || root.BilikaraRemoteTransport?.mode === "internet") return "";
    if (item.cache_status === "failed") {
      if (local.detail && root.BilikaraLocalVideoPlayback?.reasonText) {
        return root.BilikaraLocalVideoPlayback.reasonText(local.detail, t);
      }
      return reason(t, local.reason, local.device_name);
    }
    if (!local.transferring) return "";
    return t(item.cache_status === "downloading" ? "localVideo.receiving" : "localVideo.waiting", {device:local.device_name});
  }

  // The native picker never takes a path. A Remote App owns its own grants
  // and upload transport, independently of the Host's shell.
  async function pick(kind) {
    const picker = root.BilikaraLocalVideoPicker;
    if (!picker?.pick) throw Object.assign(new Error(), {code:"unavailable"});
    const result = await picker.pick(kind);
    if (result === null) return null;
    const {grant, name, size} = result || {};
    if (!files.opaque(grant) || typeof name !== "string" || !name.trim() || /[\\/\x00-\x1f]/.test(name)
        || kind === "file" && (!Number.isSafeInteger(size) || size < 0)) {
      throw Object.assign(new Error(), {code:"invalid_file"});
    }
    return {grant, name, size};
  }

  // Without transfers only the Host has files: a Remote keeps the list and its
  // requests, without a picker, a device of its own or anything to manage.
  function create({remote, transfers, t, language, headers, get, post, requester, add, requested, duplicate,
    turn, notify, detail, formatBytes, formatDuration, bindInfo, closeInfo, modal, active, positionDialog}) {
    const {writeLabel, createExportGuard, bindBackdropDismiss} = root.BilikaraExportGuard;
    const browse = root.BilikaraBrowseSearch;
    const tr = (key, params) => t(`localVideo.${key}`, params);
    const byId = id => document.getElementById(id);
    const tab = document.querySelector(remote ? '[data-remote-search-mode="local"]' : '[data-search-mode="local"]');
    const input = byId("search-query"), submit = byId("search-button"), form = byId("search-form");
    const link = byId("url-input"), quickForm = link.form;
    const secondary = remote ? "ghost-button" : "toolbar-button";
    const pill = key => button(secondary + " settings-tool-button", t(key));
    const name = device => device.own ? tr("own") : device.host ? tr("host") : device.name;
    const api = (action, body) => post(base + action, body);
    const read = async (action, params = {}) => {
      const response = await get(base + action + "?" + new URLSearchParams(params), {headers:headers(), cache:"no-store"});
      const result = await response.json();
      if (!response.ok || !result.ok) throw Object.assign(new Error(), {code:result.code});
      return result.data;
    };
    const native = remote && transfers && root.BilikaraLocalVideoPicker?.library?.bind(root.BilikaraLocalVideoPicker);
    const web = remote && transfers && !native ? files.library(api, session) : null;
    const own = native || api;
    const changed = Symbol("index revision changed");
    async function listing(action) {
      const fetchPage = params => native && action === "folders" ? native(action, params) : read(action, params);
      const first = await fetchPage({});
      let page = first;
      while (page.has_more && !disposed) {
        const offset = first[action].length;
        if (!offset || page.next_offset !== offset) throw new Error();
        page = await fetchPage({offset});
        if (page.revision !== first.revision && !disposed) return listing(action);
        if (!page[action].length) throw new Error();
        first[action].push(...page[action]);
      }
      return first;
    }
    let disposed = false, generation = 0, dirty = true, seen, query = "", device = null, devices = [];
    let chosen = null, managing = null, transfer = null, sending = null, asking = false, question = null;
    const tabLabel = tab.dataset.i18n, placeholder = input.dataset.i18nPlaceholder;
    const oldDraft = input.value;
    tab.dataset.i18n = "localVideo.tab";
    input.value = "";
    const panel = form.parentElement;
    panel.classList.add("has-local-videos");
    const path = node("div", "local-video-path");
    const back = button("tag-browser-back", t("common.back")), heading = node("strong", ""), count = node("span", "");
    const manage = pill("localVideo.manage");
    back.id = "local-video-back";
    path.append(back, heading, count, manage);
    path.hidden = true;
    byId("search-message").after(path);
    function emptyText(list) {
      if (list.failure) return t("search.loadFailed");
      if (list === songs && query) return tr("noMatch");
      if (list !== songs || !device?.own) return tr("empty");
      if (!web) return tr("addFolderHint");
      return tr(canChooseFolder ? "chooseFolderHint" : "chooseFilesHint");
    }
    function makeList(devicesOnly) {
      const frame = node("div", "local-video-frame" + (remote ? "" : " android-result-frame"));
      const grid = node("div", "local-video-grid");
      frame.hidden = true;
      frame.append(grid);
      path.before(frame);
      const pager = root.BilikaraResultPager.create(grid, {
        translate:t, fit:!remote, footer:remote ? null : frame, retainPages:true,
        reportError:() => notify(t("search.loadFailed"), true),
        renderPending(target, length) {
          target.replaceChildren(...Array.from({length}, () => {
            const outline = node("div", "search-wait-card result-page-placeholder");
            outline.setAttribute("aria-hidden", "true");
            outline.append(node("i", "search-wait-line"), node("i", "search-wait-line"));
            return outline;
          }));
        },
        renderItems(items, _empty, target = grid) {
          const list = devicesOnly ? home : songs;
          target.replaceChildren(...(items.length ? items.map(item => card(item, devicesOnly))
            : [browse.empty(emptyText(list), t)]));
        },
      });
      pager.hide();
      frame.addEventListener("click", event => {
        if (!event.target.closest("[data-browse-retry]")) return;
        event.stopPropagation();
        load();
      });
      return {frame, grid, pager};
    }
    const home = makeList(true), songs = makeList(false);
    // Keep the device page mounted behind its list, including the reader's page.
    path.after(home.frame, songs.frame);
    function card(item, devicesOnly) {
      const source = devicesOnly ? item : item.device;
      const row = button("follow-up-button local-video-card");
      // Only song titles use the compact cards' scrolling second line.
      const title = devicesOnly ? node("span", "local-video-device-name", name(source))
        : node("span", "follow-up-name", item.title);
      const meta = node("span", "follow-up-count");
      const folder = !devicesOnly && device && item.folder;
      const origin = folder || name(source);
      row.disabled = item.supported === false;
      const summary = devicesOnly ? tr("count", {count:item.count}) : row.disabled ? tr("unsupported") : origin;
      meta.append(icon(folder ? "folder" : source.kind), node("span", "local-video-source", summary));
      if (!devicesOnly && !row.disabled) {
        const size = item.duration > 0 ? formatDuration(item.duration) : formatBytes(item.size);
        meta.append(node("span", "local-video-measure", "· " + size));
      }
      row.append(title, meta);
      row.addEventListener("click", () => {
        if (devicesOnly) {
          device = item;
          input.value = query = "";
          load();
        } else detail.openLocal(item);
      });
      return row;
    }

    function header() {
      writeLabel(tab, tr("tab"));
      input.dataset.i18nPlaceholder = device?.own ? "localVideo.insideOwn" : device ? "localVideo.inside" : "localVideo.search";
      input.placeholder = t(input.dataset.i18nPlaceholder);
      browse.primary(form, {translate:t});
      path.hidden = !device;
      writeLabel(back, t("common.back"));
      heading.textContent = device ? name(device) : "";
      count.textContent = device ? tr("count", {count:device.count}) : "";
      count.hidden = !device;
      manage.hidden = !device?.own;
      writeLabel(manage, tr("manage"));
    }

    // Private titles never go to a server to deduplicate a search. Only when
    // there are local hits do we need the other matches to resolve ties.
    async function results(target, q, ticket) {
      const local = target?.own && web;
      let mine = web && (!target || local) ? web.search(q) : [];
      if (native && !target) {
        const first = await native("search", {q, offset:0, limit:48});
        mine = first.items.slice();
        let page = first;
        while (ticket === generation && page.has_more) {
          const offset = mine.length;
          page = await native("search", {q, offset, limit:48});
          if (first.revision !== page.revision) throw changed;
          if (page.offset !== offset || !page.items.length) throw new Error();
          mine.push(...page.items);
        }
      }
      const source = devices.find(item => item.own);
      const localHits = mine.map(entry => ({...entry, device:source}));
      if (local) return {items:localHits, matched_count:localHits.length};
      const readPage = async ({offset, limit}) => {
        const params = {q, offset, limit};
        if (target) params.device_id = target.id;
        const page = target?.own && native ? await native("search", params) : await read("search", params);
        if (!Array.isArray(page.items) || !Number.isSafeInteger(page.matched_count)
            || page.offset !== offset || page.items.length > limit
            || page.has_more && (!page.items.length || page.next_offset !== offset + page.items.length)) throw new Error();
        return page;
      };
      // The pager needs entire rows even when long UTF-8 titles split a reply.
      const batch = async ({offset, limit}) => {
        const result = await readPage({offset, limit});
        while (result.has_more && result.items.length < limit && ticket === generation) {
          const next = await readPage({offset:result.next_offset, limit:limit - result.items.length});
          if (next.revision !== result.revision) throw changed;
          result.items.push(...next.items);
          result.has_more = next.has_more;
          result.next_offset = next.next_offset;
        }
        return result;
      };
      const first = await batch({offset:0, limit:48});
      if (!mine.length) return {...first, load:async params => {
        try {
          const page = await batch(params);
          if (page.revision !== first.revision) throw changed;
          return page;
        } catch (error) {
          if (error !== changed) throw error;
          if (ticket === generation) await load(true);
          // The refreshed pager discards this abandoned read.
          return {items:[], has_more:false, offset:params.offset};
        }
      }};
      const hits = new Map();
      let page = first;
      while (ticket === generation) {
        for (const item of page.items) hits.set(files.key(item), item);
        if (!page.has_more) break;
        page = await batch({offset:page.next_offset, limit:48});
        if (page.revision !== first.revision) throw changed;
      }
      for (const item of localHits) {
        const key = files.key(item);
        if (!hits.has(key) || !hits.get(key).device.host) hits.set(key, item);
      }
      return {items:[...hits.values()], matched_count:hits.size};
    }
    async function load(restart = false) {
      const ticket = ++generation;
      dirty = false;
      header();
      const list = device || query ? songs : home;
      const other = list === songs ? home : songs;
      other.frame.hidden = true;
      browse.wait(other.grid, false);
      other.frame.classList.remove("is-loading");
      list.frame.hidden = false;
      submit.disabled = true;
      submit.setAttribute("aria-busy", "true");
      const positionKey = JSON.stringify([device?.id, query]);
      const wait = !list.grid.childElementCount || list === songs && list.position !== positionKey;
      list.position = positionKey;
      list.failure = false;
      list.frame.classList.toggle("is-loading", wait);
      browse.wait(list.grid, wait);
      const show = data => {
        list.frame.classList.remove("is-loading");
        browse.wait(list.grid, false);
        list.pager.update({key:ticket, positionKey:restart === true ? undefined : positionKey, items:data.items, total:data.matched_count,
          itemKey:item => list === home ? item.id : JSON.stringify([item.device.id, item.file_id]),
          hasMore:Boolean(data.has_more), load:data.load, pageSize:root.BilikaraResultPager.documentPageSize.compact,
          language:language()});
      };
      try {
        if (device?.own && web) {
          device.count = web.count;
          header();
        } else if (list === home || !devices.length || device) {
          const data = await listing("devices");
          if (ticket !== generation) return;
          devices = data.devices.filter(item => transfers || !remote || !item.own);
          const self = devices.find(item => item.own);
          if (web && self) self.count = web.count;
          if (native && self) self.count = (await native("folders", {})).count;
          if (ticket !== generation) return;
          if (device) {
            const found = devices.find(item => item.id === device.id);
            if (!found) throw new Error();
            device = found;
            header();
          }
        }
        const data = list === home ? {items:devices, matched_count:devices.length} : await results(device, query, ticket);
        if (ticket !== generation) return;
        show(data);
      } catch (error) {
        if (ticket === generation) {
          if (error === changed) return load(true);
          list.failure = true;
          show({items:[], matched_count:0});
        }
      } finally {
        if (ticket === generation) {
          browse.wait(list.grid, false);
          submit.disabled = false;
          submit.removeAttribute("aria-busy");
        }
      }
    }
    function search() {
      if (submit.disabled) return;
      query = input.value.trim();
      return load();
    }
    function up() {
      if (path.hidden || !active() || !path.getClientRects().length) return false;
      device = null;
      query = input.value = "";
      load();
      input.focus({preventScroll:true});
      return true;
    }
    back.addEventListener("click", up);

    const dialog = document.createElement("dialog");
    dialog.className = "history-export-dialog local-video-dialog";
    dialog.id = "local-video-dialog";
    dialog.setAttribute("aria-labelledby", "local-video-title");
    const head = node("div", remote ? "binding-sheet-head" : "selection-modal-head");
    const title = node("h2", "");
    title.id = "local-video-title";
    const close = button(remote ? "binding-sheet-close" : "banner-close icon-close");
    close.innerHTML = '<svg class="close-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg>';
    const body = node("div", "local-video-body"), actions = node("div", "local-video-actions");
    const message = node("div", "local-video-message");
    message.setAttribute("role", "status");
    head.append(title, close);
    dialog.append(head, body, message, actions);
    document.body.append(dialog);
    const dismiss = () => dialog.close();
    close.addEventListener("click", dismiss);
    bindBackdropDismiss(dialog, () => !dialog.querySelector('[aria-busy="true"]'));
    const unregister = modal?.register("localVideos", {native:true, isOpen:() => dialog.open, root:() => dialog,
      initialFocus:() => actions.firstElementChild || close, escape:dismiss});
    dialog.addEventListener("close", () => {
      closeInfo();
      managing = question = null;
      modal?.closed("localVideos");
    });
    dialog.addEventListener("cancel", event => {
      if (dialog.querySelector(".is-visible") && closeInfo()) event.preventDefault();
    });
    body.addEventListener("scroll", () => closeInfo(), {passive:true});
    function openDialog() {
      closeInfo();
      dialog.returnValue = "";
      message.textContent = "";
      close.setAttribute("aria-label", t("common.close"));
      dialog.showModal();
      positionDialog?.(dialog);
      modal?.opened("localVideos");
    }
    function translateQuestion() {
      title.textContent = question.title();
      body.textContent = question.explanation();
      writeLabel(actions.firstElementChild, t("common.cancel"));
      writeLabel(actions.lastElementChild, t("request.duplicateAction"));
    }
    function confirm(titleText, explanation) {
      if (disposed || dialog.open) return false;
      question = {title:titleText, explanation};
      const cancel = button(remote ? "ghost-button" : "toolbar-button", t("common.cancel"));
      const accept = button(remote ? "primary-button" : "next-button", t("request.duplicateAction"));
      actions.replaceChildren(cancel, accept);
      translateQuestion();
      cancel.addEventListener("click", dismiss);
      accept.addEventListener("click", () => dialog.close("confirm"));
      openDialog();
      cancel.focus();
      return new Promise(resolve => dialog.addEventListener("close", () => resolve(dialog.returnValue === "confirm"), {once:true}));
    }
    function help(label, key, text = key + "Help") {
      const [wrap, trigger, bubble] = remote ? ["info-trigger-wrap", "remote-info-button", "remote-tooltip-bubble"]
        : ["cache-advanced-info", "cache-advanced-info-button", "cache-advanced-tooltip"];
      const info = node("span", wrap), action = button(trigger), tip = node("span", bubble);
      tip.id = "local-video-" + key + "-help";
      action.id = tip.id + "-button";
      tip.setAttribute("role", "tooltip");
      tip.setAttribute("popover", "manual");
      root.BilikaraHelpText.fill(tip, tr(text));
      action.setAttribute("aria-label", t("common.moreInfo"));
      action.setAttribute("aria-expanded", "false");
      action.setAttribute("aria-describedby", tip.id);
      action.append(node("span", "contextual-info-glyph", "i"));
      info.append(action, tip);
      label.classList.add(remote ? "remote-contextual-info-region" : "cache-contextual-info-region");
      label.replaceChildren(node("span", "", tr(key)), info);
      bindInfo(label);
    }
    const fileInput = (multiple, directory = false) => {
      const picker = document.createElement("input");
      picker.type = "file";
      picker.multiple = multiple;
      if (directory) picker.webkitdirectory = true;
      picker.hidden = true;
      return picker;
    };
    const canChooseFolder = web && "webkitdirectory" in fileInput(true);
    function report(error) {
      const text = error?.code ? reason(t, error.code) : t("error.requestFailed");
      if (dialog.open && managing) message.textContent = text;
      else notify(text, true);
    }
    function settings() {
      return web ? {folders:web.folders(), sharing:web.sharing} : listing("folders");
    }
    function describeFolder(copy, folder) {
      copy.classList.toggle("is-unreadable", folder.state === "unreadable");
      const info = folder.state === "unreadable" ? reason(t, folder.reason)
        : tr("count", {count:folder.count}) + (folder.unsupported ? " · " + tr("unsupportedCount", {count:folder.unsupported}) : "");
      copy.replaceChildren(node("strong", "", folder.name || tr("selectedFiles")), node("span", "", info));
    }
    function updateAge(updatedAt) {
      const minutes = Math.max(0, Math.floor((Date.now() / 1000 - updatedAt) / 60));
      return updatedAt == null ? tr("never")
        : minutes < 1 ? tr("updatedNow")
        : minutes < 60 ? tr("updated", {count:minutes})
        : minutes < 1440 ? tr("updatedHours", {count:Math.floor(minutes / 60)})
        : tr("updatedDays", {count:Math.floor(minutes / 1440)});
    }
    // Scan revisions are paced by the Host. The final revision can arrive
    // during a read or a picker, so keep one trailing read for this dialog.
    async function refreshSettings(owner) {
      if (!owner.pending || owner.busy || owner.reading || owner !== managing || !dialog.open) return;
      owner.reading = true;
      owner.pending = false;
      const previous = owner.data;
      try {
        // Leave the active controls and any action message alone on failure.
        const data = await settings().catch(() => null);
        if (!data || owner !== managing || !dialog.open || owner.busy || previous !== owner.data) return;
        owner.data = data;
        const scroll = body.scrollTop;
        if (previous && data.revision === previous.revision) {
          // A scan changes the counts, not the settings revision or the
          // controls. Keep even a focused button or an open help tip intact.
          const copies = body.querySelectorAll(".local-video-folder");
          data.folders.forEach((folder, index) => describeFolder(copies[index], folder));
          body.querySelector(".local-video-updated").textContent = updateAge(data.updated_at);
        } else renderSettings(data);
        body.scrollTop = scroll;
      } finally {
        owner.reading = false;
        refreshSettings(owner);
      }
    }
    async function edit(control, operation) {
      const owner = managing;
      if (!owner || owner.busy) return;
      message.textContent = "";
      const guard = createExportGuard(body.querySelectorAll('button:not([aria-describedby]), input[type="checkbox"]'));
      owner.busy = true;
      if (owner.reading) owner.pending = true;
      try {
        await guard.run(async () => {
          await operation();
          if (disposed) return;
          dirty = true;
          if (owner === managing && dialog.open) {
            owner.pending = false;
            owner.data = await settings();
            if (owner === managing && dialog.open) renderSettings(owner.data, control);
          }
          if (active()) load();
        });
      } catch (error) {
        if (owner === managing) {
          if (control.type === "checkbox") control.checked = !control.checked;
          report(error);
        }
      } finally {
        owner.busy = false;
        refreshSettings(owner);
      }
    }
    function renderSettings(data, fallbackFocus) {
      // Disabling the action can leave focus on the body. A move to Close wins.
      const focused = document.activeElement;
      const restore = body.contains(focused) ? focused
        : focused === document.body || focused === dialog ? fallbackFocus : null;
      const removals = () => [...body.querySelectorAll(".local-video-folder + button")];
      const previousRow = restore ? removals().indexOf(restore) : -1;
      const row = (...children) => {
        const line = node("div", "local-video-row");
        line.append(...children);
        body.append(line);
        return line;
      };
      body.replaceChildren();
      if (data.notice === "archived" || data.notice === "disabled") {
        body.append(node("p", "local-video-note", tr(data.notice === "archived" ? "archived" : "disabledLibrary")));
      }
      const addFolder = pill(web ? "localVideo.chooseFolder" : "localVideo.add");
      addFolder.id = "local-video-add-folder";
      const tools = row(node("strong", "", tr(web ? "videos" : "folders")));
      if (web) {
        tools.classList.add("local-video-pickers");
        const group = node("div", "local-video-picker-actions");
        tools.append(group);
        const select = (control, directory) => {
          const picker = fileInput(true, directory);
          control.addEventListener("click", () => { picker.value = ""; picker.click(); });
          picker.addEventListener("change", () => {
            if (picker.files.length) edit(control, () => web.add(picker.files, directory));
          });
          group.append(control, picker);
        };
        const addFiles = pill("localVideo.chooseFiles");
        addFiles.id = "local-video-add-files";
        select(addFiles, false);
        if (canChooseFolder) select(addFolder, true);
      } else {
        tools.append(addFolder);
        addFolder.addEventListener("click", () => edit(addFolder, async () => {
          const selected = await pick("folder");
          if (selected && !disposed) await own("add", {grant:selected.grant, expected_revision:data.revision});
        }));
      }
      for (const folder of data.folders) {
        const remove = pill("common.remove");
        remove.id = "local-video-remove-" + folder.id;
        const copy = node("div", "local-video-folder");
        describeFolder(copy, folder);
        row(icon("folder"), copy, remove);
        remove.addEventListener("click", () => edit(remove, () => web ? web.remove(folder.id)
          : own("remove", {folder_id:folder.id, expected_revision:data.revision})));
      }
      if (web) body.append(node("p", "local-video-note", tr("forget")));
      function toggle(key, field, text) {
        const label = node("div", "help-label");
        help(label, key, text);
        const track = node("label", "cache-preview-field");
        const control = document.createElement("input");
        control.type = "checkbox";
        control.setAttribute("role", "switch");
        control.setAttribute("aria-label", tr(key));
        control.setAttribute("aria-describedby", "local-video-" + key + "-help");
        control.checked = data[field] === true;
        control.id = "local-video-" + field;
        const visual = node("span", "cache-preview-switch");
        visual.setAttribute("aria-hidden", "true");
        visual.append(node("span", "cache-preview-switch-thumb"));
        track.append(control, visual);
        row(label, track);
        control.addEventListener("change", () => edit(control, () => web ? web.share(control.checked)
          : own("settings", {expected_revision:data.revision, [field]:control.checked})));
      }
      toggle("share", "sharing", transfers ? undefined : "shareListHelp");
      if (!remote && transfers) toggle("receive", "accept_transfers");
      if (!web) {
        const refresh = pill("localVideo.refresh");
        refresh.id = "local-video-refresh";
        const age = node("span", "local-video-updated", updateAge(data.updated_at));
        row(age, refresh);
        refresh.addEventListener("click", () => edit(refresh, () => own("update", {expected_revision:data.revision})));
      }
      positionDialog?.(dialog);
      if (restore) {
        const rows = removals();
        const next = byId(restore.id) || rows[Math.min(previousRow, rows.length - 1)] || tools.querySelector("button");
        next.focus({preventScroll:true});
      }
    }
    manage.addEventListener("click", async () => {
      if (dialog.open || manage.disabled) return;
      const owner = {busy:true, reading:false, pending:false};
      managing = owner;
      const heading = node("span", "help-label");
      title.replaceChildren(heading);
      help(heading, "manageTitle");
      actions.replaceChildren();
      body.textContent = t("search.browseLoading");
      openDialog();
      try {
        await createExportGuard([manage]).run(async () => {
          owner.data = await settings();
          if (managing === owner && dialog.open) renderSettings(owner.data);
        });
      } catch (error) {
        if (managing === owner && dialog.open) { body.textContent = ""; report(error); }
      } finally {
        owner.busy = false;
        refreshSettings(owner);
      }
    });

    const linkRow = node("div", "local-video-link");
    link.before(linkRow);
    const choose = button(remote ? "secondary-button" : "toolbar-button");
    choose.id = "local-video-choose";
    const caption = node("span", "local-video-caption");
    choose.append(icon("video"), caption);
    const single = fileInput(false);
    const selection = node("div", "local-video-selection search-input-wrap");
    const filename = node("span", "local-video-filename"), size = node("span", "local-video-size");
    const drop = button("search-clear-button");
    drop.innerHTML = close.innerHTML;
    selection.append(icon("video"), filename, size, drop);
    linkRow.append(link, choose, selection, single);
    function select(item) {
      chosen = item;
      selection.hidden = !item;
      link.hidden = Boolean(item);
      choose.hidden = link.hidden || remote && !transfers;
      filename.textContent = item?.name || "";
      size.textContent = item ? formatBytes(item.size) : "";
      single.value = "";
    }
    select(null);
    drop.addEventListener("click", () => { select(null); link.focus(); });
    single.addEventListener("change", () => {
      const file = single.files[0];
      if (!file) return;
      try { select({...files.describe(file), name:file.name}); }
      catch (error) { report(error); }
    });
    choose.addEventListener("click", async () => {
      if (web) return single.click();
      try {
        await createExportGuard([choose]).run(async () => {
          const grant = await pick("file");
          if (grant && !disposed) select(grant);
        });
      } catch (error) { report(error); }
    });

    async function request(item, position, fromHistory = false) {
      if (disposed || asking) return false;
      const singer = requester();
      if (!singer) return false;
      asking = true;
      let release;
      try {
        if (turn) release = await turn();
        if (disposed) return false;
        const travel = item.device ? !item.device.host : remote;
        if (travel && item.size > 1024 ** 3 && !await confirm(
          () => tr("large", {size:formatBytes(item.size)}), () => tr("largeNote"))) return false;
        if (disposed) return false;
        let source;
        if (web && item.file) source = await web.register(item);
        else if (item.grant) source = await own("register", {grant:item.grant});
        else if (!fromHistory && native && item.device.own) source = await native("register", {file_id:item.file_id});
        else source = {device_id:item.device.id, file_id:item.file_id};
        if (disposed) return false;
        if (!files.opaque(source.device_id) || !files.opaque(source.file_id)) throw new Error();
        const localVideo = {device_id:source.device_id, file_id:source.file_id};
        const submit = allowRepeat => add(undefined, position, {requesterName:singer, localVideo, allowRepeat});
        let result;
        try { result = await submit(false); }
        catch (error) {
          if (error.code !== "duplicate_session_request") throw error;
          const data = error.payload;
          if (disposed || !await confirm(() => t("request.duplicateTitle"),
            () => duplicate(data.duplicate_item, data.session_entry, data.active_item)) || disposed) return false;
          result = await submit(true);
        }
        if (!disposed) requested(result, position);
        return true;
      } catch (error) {
        if (!disposed) report(error);
        // A picker may already have replaced this selection during register or add.
        if (!disposed && chosen === item && ["invalid_file", "file_gone", "permission"].includes(error?.code)) {
          select(null);
          choose.focus();
        }
        return false;
      } finally {
        if (release) release();
        asking = false;
      }
    }
    async function quick(position) {
      const item = chosen;
      if (!item || asking) return;
      const buttons = [quickForm.querySelector('[type="submit"]'), byId(remote ? "add-next-button" : "queue-next-button")];
      const pressed = buttons[position === "next" ? 1 : 0];
      if (pressed.disabled) return;
      const key = pressed.dataset.i18n;
      await createExportGuard(buttons).run(async () => {
        pressed.dataset.i18n = "search.adding";
        writeLabel(pressed, t("search.adding"));
        try {
          if (await request(item, position) && chosen === item) select(null);
        } finally {
          pressed.dataset.i18n = key;
          writeLabel(pressed, t(key));
        }
      });
    }
    // Search, queue and history carry opaque IDs, never arbitrary image URLs.
    // Remember stale IDs across paints and reopened details for this session.
    const covers = new URL(base + "covers/", root.location.href).href;
    const failedCovers = new Set();
    function coverUrl(id) {
      return files.opaque(id) && !failedCovers.has(id) ? covers + id : "";
    }
    function failedCover({target}) {
      if (target.tagName !== "IMG" || !target.src.startsWith(covers)) return;
      const id = target.src.slice(covers.length);
      if (!files.opaque(id) || !target.complete || target.naturalWidth) return;
      if (failedCovers.size >= 128) failedCovers.delete(failedCovers.values().next().value);
      failedCovers.add(id);
    }
    document.addEventListener("error", failedCover, true);

    let snapshot;
    function detailCoverUrl(item) {
      if (item.id && item.item_incarnation_id) {
        const row = root.BilikaraLocalVideoPlayback.snapshotRow(item, snapshot);
        return coverUrl(row?.local_video?.cover);
      }
      // The search result may predate the cover. Only join on both IDs:
      // LAN queue rows without source IDs cannot be matched by title.
      const direct = coverUrl(item.cover);
      if (direct || !files.opaque(item.file_id) || !files.opaque(item.device?.id)) return direct;
      const matches = entry => {
        const source = entry?.media_source;
        return source?.provider === "local" && source.device_id === item.device.id && source.file_id === item.file_id;
      };
      const playing = matches(snapshot.current_item) ? snapshot.current_item : snapshot.playlist?.find(matches);
      const queued = coverUrl(playing?.local_video?.cover);
      if (queued) return queued;
      for (const records of [snapshot.history, snapshot.session_history]) {
        const record = records?.find(entry => entry.local_video?.file_id === item.file_id
          && entry.local_video.device?.id === item.device.id);
        const url = coverUrl(record?.local_video.cover);
        if (url) return url;
      }
      return "";
    }
    function syncDetailCover(container, item) {
      const url = detailCoverUrl(item);
      const previous = container.querySelector(".local-video-cover");
      if (!url) return previous?.remove();
      if (previous?.src === url) return;
      const cover = previous || node("img", "local-video-cover");
      if (!previous) {
        cover.alt = "";
        cover.referrerPolicy = "no-referrer";
        cover.addEventListener("error", () => cover.remove());
        container.prepend(cover);
      }
      cover.src = url;
    }
    function facts(container, item) {
      const line = node("div", "local-video-origin");
      line.append(icon(item.device.kind), node("span", "", name(item.device)));
      container.replaceChildren(line);
      if (item.artist) container.prepend(node("div", "local-video-artist", item.artist));
      syncDetailCover(container, item);
      if (item.folder) {
        const folder = node("div", "local-video-origin");
        folder.append(icon("folder"), node("span", "", item.folder));
        container.append(folder);
      }
      const metrics = node("div", "song-detail-metrics");
      function metric(label, text) {
        const field = node("div", "song-detail-metric");
        field.append(node("span", "", tr(label)), node("strong", "", text));
        metrics.append(field);
      }
      if (Number.isSafeInteger(item.size)) metric("size", formatBytes(item.size));
      if (item.duration > 0) metric("duration", formatDuration(item.duration));
      if (item.audio_tracks > 0) metric("tracks", tr("trackCount", {count:item.audio_tracks}));
      container.append(metrics);
      const hint = playbackHints.get(item.hint);
      if (hint) container.append(node("p", "local-video-origin", tr(hint)));
    }

    const sendingRow = node("div", "local-video-sending");
    const label = node("span", ""), cancel = pill("common.cancel");
    const reselect = pill("localVideo.choose"), replacement = fileInput(false);
    reselect.addEventListener("click", () => {
      const event = transfer;
      replacement.value = "";
      replacement.onchange = async () => {
        if (!replacement.files.length || event !== transfer) return;
        try {
          await createExportGuard([reselect]).run(() => web.resume(event, replacement.files[0]));
        } catch (error) { if (event === transfer) report(error); }
        finally { replacement.value = ""; }
      };
      replacement.click();
    });
    sendingRow.append(label, reselect, replacement, cancel);
    sendingRow.hidden = true;
    if (remote) document.querySelector(".request-panel .panel-head").after(sendingRow);
    let paintAt = 0, timer;
    function paint(event) {
      const changed = transfer?.transfer_id !== event?.transfer_id || transfer?.phase !== event?.phase;
      transfer = event;
      clearTimeout(timer);
      sendingRow.hidden = !event;
      if (!event) return;
      const remaining = paintAt + 1000 - Date.now();
      if (!changed && remaining > 0) {
        timer = setTimeout(() => paint(transfer), remaining);
        return;
      }
      paintAt = Date.now();
      reselect.hidden = event.phase !== "reselect" || !web;
      const key = event.phase === "reselect" ? "reselect" : event.phase === "slowed" ? "slowed" : event.phase === "waiting" ? "standby" : "sending";
      label.textContent = tr(key, {singer:event.requester_name, title:event.title, progress:event.progress});
    }
    if (web) {
      sending = files.sender({
        lookup:web.lookup, retain:web.retain, release:web.release, paint,
        unsupported(fileId) {
          const item = web.lookup(fileId);
          if (!item) return;
          item.supported = false;
          dirty = true;
          if (active()) load();
        },
        stop:body => api("stop", body),
        failed:code => notify(reason(t, code), true),
        async send(params, bytes, signal) {
          const response = await fetch(base + "block?" + new URLSearchParams(params), {
            method:"POST", credentials:"same-origin", redirect:"error", signal,
            headers:headers({"Content-Type":"application/octet-stream"}), body:bytes,
          });
          if (!response.ok || !(await response.json()).ok) throw Object.assign(new Error(), {status:response.status});
        },
      });
    }
    cancel.addEventListener("click", async () => {
      try {
        await createExportGuard([cancel]).run(() => web ? sending.cancel() : native("cancel", {transfer_id:transfer.transfer_id}));
      } catch (error) { report(error); }
    });

    function localize() {
      header();
      writeLabel(caption, tr("choose"));
      choose.setAttribute("aria-label", tr("choose"));
      choose.title = tr("choose");
      drop.setAttribute("aria-label", t("common.remove"));
      writeLabel(cancel, t("common.cancel"));
      writeLabel(reselect, tr("choose"));
      detail.localizeVideo();
      close.setAttribute("aria-label", t("common.close"));
      if (question) translateQuestion();
      for (const list of [home, songs]) {
        list.pager.localize(language());
        const empty = list.grid.querySelector(".search-empty");
        if (empty) empty.replaceWith(browse.empty(emptyText(list), t));
      }
      if (transfer) { paintAt = 0; paint(transfer); }
      if (dialog.open && managing?.data && !managing.busy) {
        const focused = title.contains(document.activeElement) ? document.activeElement : null;
        const heading = node("span", "help-label");
        title.replaceChildren(heading);
        help(heading, "manageTitle");
        renderSettings(managing.data, focused);
      }
    }
    localize();
    return {
      search, up, facts, request, quick, localize, coverUrl,
      get selected() { return Boolean(chosen); },
      show() { if (dirty && active()) load(); },
      sync(data) {
        snapshot = data;
        const mark = data.local_videos?.revision;
        if (detail.localItem) syncDetailCover(detail.root.querySelector(".local-video-facts"), detail.localItem);
        if (seen !== mark) {
          dirty = true;
          seen = mark;
          if (managing && !remote) {
            managing.pending = true;
            refreshSettings(managing);
          }
        }
        this.show();
      },
      receive(event) {
        if (web) return sending.receive(event);
        if (native && event.phase !== "release") paint(event.phase === "end" ? null : event);
      },
      dispose() {
        disposed = true;
        document.removeEventListener("error", failedCover, true);
        generation++;
        sending?.reset();
        web?.clear();
        select(null);
        clearTimeout(timer);
        if (dialog.open) dismiss();
        unregister?.();
        if (detail.root.querySelector(".local-video-facts")) detail.close({immediate:true});
        for (const list of [home, songs]) {
          list.pager.dispose();
          list.frame.remove();
        }
        dialog.remove();
        sendingRow.remove();
        linkRow.before(link);
        link.hidden = false;
        linkRow.remove();
        path.remove();
        panel.classList.remove("has-local-videos");
        submit.disabled = false;
        submit.removeAttribute("aria-busy");
        tab.dataset.i18n = tabLabel;
        writeLabel(tab, t(tabLabel));
        input.dataset.i18nPlaceholder = placeholder;
        input.placeholder = t(placeholder);
        input.value = oldDraft;
        browse.primary(form, {translate:t});
      },
    };
  }

  let options, current, session;
  root.BilikaraLocalVideos = {
    install(settings) { options = settings; },
    sync(snapshot) {
      if (!options) return;
      const allowed = snapshot?.capabilities?.local_videos === 1 && (!options.remote ||
        (root.BilikaraRemoteTransport?.mode === "local" && options.registered(snapshot)));
      const transfers = snapshot?.capabilities?.local_video_transfers === 1;
      const key = JSON.stringify([snapshot?.state_epoch, snapshot?.remote_session_id, options.identity?.(), transfers]);
      if (current && (!allowed || session !== key)) {
        current.dispose();
        current = null;
      }
      if (!allowed) return;
      session = key;
      if (!current) current = create({...options, transfers});
      current.sync(snapshot);
    },
    get current() { return current; },
    status,
  };
})(globalThis);
