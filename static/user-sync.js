/* Private Host account management. The phone and desktop mount the same settings group. */
(function () {
  "use strict";
  const byId = id => document.getElementById(id);
  const dialog = byId("user-sync-dialog");
  const content = byId("user-sync-list");
  const tab = byId("user-sync-category");
  const memberSelect = byId("user-sync-member");
  const status = byId("user-sync-status");
  const feedback = byId("user-sync-feedback");
  const tr = key => t(`userSync.${key}`);
  let info = null, marker = "", busy = false, page = 0, choosing = false;

  const prompt = byId("remote-names-prompt");
  const allowNames = byId("remote-names-toggle");
  const suppress = byId("remote-names-suppress");
  let savingNames = false;
  let answeredPrompt = "";
  let observedEpoch = null;

  function syncRemoteNames(meta, enabled, stamp) {
    if (meta && observedEpoch !== state.data.state_epoch) {
      observedEpoch = state.data.state_epoch;
      // A newly opened Host page only observes future QR completions.
      if (meta.qr_prompt) answeredPrompt = stamp;
    }
    byId("remote-names-setting").hidden = !enabled;
    allowNames.disabled = savingNames || !enabled;
    if (!savingNames) allowNames.checked = Boolean(enabled && meta.allow_remote_names);
    if (!enabled || !meta.qr_prompt || answeredPrompt === stamp) {
      if (prompt.open) prompt.close();
    } else if (!prompt.open || prompt.dataset.generation !== stamp) {
      suppress.checked = false;
      byId("remote-names-error").textContent = "";
      prompt.dataset.generation = stamp;
      if (!prompt.open) prompt.showModal();
    }
  }

  async function saveNames(el, enabled, fromPrompt) {
    if (savingNames || el.disabled) return;
    const stamp = marker;
    const fields = {action:"remote_names", generation:state.data.user_sync.generation, enabled};
    if (fromPrompt) fields.suppress_prompt = suppress.checked;
    savingNames = true;
    el.setAttribute("aria-busy", "true");
    const textButton = el === byId("remote-names-yes") || el === byId("remote-names-no");
    if (textButton) el.textContent = tr("busy");
    const controls = [allowNames, suppress, ...prompt.querySelectorAll("button")];
    controls.forEach(control => { control.disabled = true; });
    const error = byId(fromPrompt ? "remote-names-error" : "user-sync-message");
    error.textContent = "";
    try {
      await apiPost("/api/user-sync", fields);
      if (fromPrompt) answeredPrompt = stamp;
      await fetchState();
    } catch (_) {
      error.textContent = tr("failed");
    } finally {
      savingNames = false;
      controls.forEach(control => { control.disabled = false; });
      el.removeAttribute("aria-busy");
      if (textButton) el.textContent = t(el.dataset.i18n);
      sync();
    }
  }

  allowNames.onchange = () => saveNames(allowNames, allowNames.checked, false);
  for (const key of ["no", "yes", "close"]) {
    const el = byId("remote-names-" + key);
    el.onclick = () => saveNames(el, key === "yes", true);
  }
  prompt.addEventListener("cancel", event => {
    event.preventDefault();
    byId("remote-names-close").click();
  });

  function button(key, parent, action, destructive) {
    const el = document.createElement("button");
    el.type = "button";
    el.className = destructive ? "toolbar-button action-destructive" : "toolbar-button";
    el.dataset.i18n = "userSync." + key;
    el.textContent = tr(key);
    el.addEventListener("click", () => action(el));
    parent.appendChild(el);
    return el;
  }
  async function load() {
    const url = "/api/user-sync";
    const response = await fetchHostApi(url, { headers: clientHeaders() });
    const envelope = await parseApiResponse(response, url);
    if (!response.ok || !envelope.ok) throw Error();
    return envelope.data;
  }
  async function guard(el, work) {
    if (busy || el.disabled) return;
    busy = true;
    const caption = el.querySelector(".settings-tool-button") || el;
    const label = caption.textContent;
    el.disabled = true;
    el.setAttribute("aria-busy", "true");
    caption.textContent = tr("busy");
    feedback.textContent = "";
    byId("user-sync-message").textContent = "";
    try { await work(); }
    catch (_) {
      const message = dialog.open ? feedback : byId("user-sync-message");
      message.textContent = tr("failed");
    } finally {
      el.disabled = false;
      el.removeAttribute("aria-busy");
      caption.textContent = caption.dataset.i18n ? t(caption.dataset.i18n) : label;
      busy = false;
      sync();
    }
  }
  function sync() {
    const meta = state.data && state.data.user_sync;
    const code = meta && meta.status || "unconfigured";
    const stamp = JSON.stringify([state.data && state.data.state_epoch, meta && meta.generation]);
    if (stamp !== marker) {
      marker = stamp; info = null;
      if (dialog.open) dialog.close();
    }
    const enabled = Boolean(meta && meta.enabled);
    syncRemoteNames(meta, enabled, stamp);
    const label=tr(code);
    if (status.dataset.syncStatus !== code) status.dataset.syncStatus = code;
    if (status.textContent !== label) status.textContent = label;
    byId("user-sync-actions").hidden = !enabled && code !== "disabled";
    byId("user-sync-toggle").hidden = !enabled && code !== "disabled";
    const toggle=byId("user-sync-toggle").firstElementChild, action=tr(enabled ? "disable" : "enable");
    if (!busy && toggle.textContent !== action) toggle.textContent = action;
    ["manage","restore","pick","roster"].forEach(key => { byId("user-sync-" + key).hidden = !enabled; });
    ["pick","roster"].forEach(key => {
      byId("user-sync-" + key + "-capacity").hidden = !enabled || !meta.singer_capacity_reached;
    });
  }
  async function command(action, fields) {
    const stamp = marker, removes = action === "delete" || action === "clear";
    let result;
    // The statistics drop their old numbers now, not when a snapshot says so.
    if (removes) window.BilikaraPlayStats?.deleting(true);
    try {
      result = await apiPost("/api/user-sync", Object.assign({
        action, generation: state.data.user_sync.generation
      }, fields || {}));
    } finally { if (removes) window.BilikaraPlayStats?.deleting(false); }
    if (stamp !== marker && result.generation !== state.data.user_sync.generation) throw Error();
    info = result;
    return result;
  }
  function clear(el) { el.textContent = ""; }
  function showMemberChoices() {
    clear(memberSelect);
    const first = new Option(tr("profileName"), "");
    first.dataset.i18n = "userSync.profileName";
    memberSelect.add(first);
    if (choosing) {
      state.data.session_user_entries.forEach(member => {
        if (!info.bindings[member.id]) memberSelect.add(new Option(member.name, member.id));
      });
    }
    byId("user-sync-member-label").hidden = memberSelect.options.length === 1;
  }
  function edit(row, question, submit, name) {
    clear(row);
    const label = document.createElement("label");
    const caption = document.createElement("span");
    caption.dataset.i18n = "userSync." + question;
    caption.textContent = tr(question);
    label.appendChild(caption);
    row.appendChild(label);
    let input;
    if (name !== undefined) {
      input = document.createElement("input");
      input.className = "host-text-input";
      input.value = name;
      row.classList.add("is-renaming");
      label.appendChild(input);
      input.focus();
    }
    button("cancel", row, render);
    button("confirm", row, el => guard(el, async () => {
      await submit(input && input.value);
      render();
    }), question === "confirmDelete" || question === "confirmClear");
  }
  async function choose(singer, member) {
    const before = state.data.session_users_version;
    const result = await command("bind", {singer_id:singer.singer_id, member, version:before});
    await fetchState();
    renderRequesterSelect(state.data.session_users);
    const id = member || Object.keys(result.bindings).find(key => result.bindings[key] === singer.singer_id);
    const option = Array.from(byId("requester-select").options).find(o => o.dataset.userId === id);
    if (option) {
      byId("requester-select").value = option.value;
      handleRequesterSelectionChange();
    }
    dialog.close();
  }
  function render() {
    if (!dialog.open || !info || !info.view) return;
    const kind = choosing ? "singers" : tab.value;
    // Choosing lists each previous name once (Rust past_names); management lists every profile.
    const rows = choosing ? (info.past_names || info.view.singers) : info.view[kind];
    const perPage = 30;
    page = Math.min(page, Math.max(0, Math.ceil(rows.length / perPage) - 1));
    clear(content);
    byId("user-sync-title").dataset.i18n = choosing ? "userSync.past" : "userSync.manage";
    byId("user-sync-title").textContent = tr(choosing ? "past" : "manage");
    tab.hidden = choosing;
    byId("user-sync-clear").hidden = choosing;
    // Capacity counts stored profiles; choosing may list fewer (same names once).
    byId("user-sync-limit").hidden = kind !== "singers" || info.view.singers.length < 30;
    if (!rows.length) {const empty=document.createElement("p");empty.dataset.i18n="userSync.empty";empty.textContent=tr("empty");content.appendChild(empty);}
    rows.slice(page * perPage, (page + 1) * perPage).forEach(item => {
      const row = document.createElement("div");
      row.className = "user-sync-row";
      content.appendChild(row);
      const name = document.createElement("span");
      row.appendChild(name);
      if (kind === "singers") {
        name.textContent = item.display_name;
        if (choosing) {
          const bound = Object.keys(info.bindings || {}).find(key => info.bindings[key] === item.singer_id);
          button("use", row, el => {
            if (memberSelect.value) {
              guard(el, () => choose(item, memberSelect.value));
              return;
            }
            const member = state.data.session_user_entries.find(u => u.name.normalize("NFC").trim() === item.display_name.normalize("NFC").trim());
            if (member && !bound) edit(row, "bind", () => choose(item, member.id));
            else guard(el, () => choose(item, bound));
          });
        } else {
          button("rename", row, () => edit(row, "rename", name => command("rename", {singer_id:item.singer_id, name}), item.display_name));
          button("remove", row, () => edit(row, "confirmDelete", () => command("delete", {singer_id:item.singer_id})), true);
        }
      } else if (kind === "songs") {
        const singer = info.view.singers.find(s => s.singer_id === item.singer_id);
        name.textContent = [singer && singer.display_name, item.bvid + " P" + item.page, new Date(item.ended_at).toLocaleString()].join(" · ");
      } else {
        const id = item.media_id || item.source_uid;
        name.textContent = id;
        const action = kind === "favlists" ? "reimport" : "readd";
        button(action, row, el => guard(el, async () => {
          await command(action, {id});
          feedback.textContent = tr("queued");
        }));
      }
    });
    byId("user-sync-pager").hidden = rows.length <= perPage;
    byId("user-sync-prev").disabled = page === 0;
    byId("user-sync-next").disabled = (page + 1) * perPage >= rows.length;
  }
  function open(el, pick) {
    guard(el, async () => {
      const stamp = marker;
      const result = await load();
      if (stamp !== marker || !result.enabled) return;
      info = result; choosing = pick; page = 0; tab.value = "singers";
      showMemberChoices(); dialog.showModal(); render();
    });
  }
  byId("user-sync-toggle").onclick = e => guard(e.currentTarget, async () => {
    await command("toggle", {enabled:!state.data.user_sync.enabled}); await fetchState();
  });
  byId("user-sync-restore").onclick = e => guard(e.currentTarget, async () => {
    await command("restore"); await fetchState();
    if (info && info.enabled) { choosing = false; page = 0; showMemberChoices(); dialog.showModal(); render(); }
  });
  ["manage","pick","roster"].forEach(key => {
    byId("user-sync-" + key).onclick = e => open(e.currentTarget, key !== "manage");
  });
  byId("user-sync-clear").onclick = () => edit(content, "confirmClear", () => command("clear"));
  byId("user-sync-close").onclick = () => dialog.close();
  const idle = node => () => !node.querySelector("[aria-busy='true']");
  window.BilikaraExportGuard.bindBackdropDismiss(dialog, idle(dialog));
  window.BilikaraExportGuard.bindBackdropDismiss(prompt, idle(prompt), () => byId("remote-names-close").click());
  tab.onchange = () => { page = 0; render(); };
  byId("user-sync-prev").onclick = () => { page--; render(); };
  byId("user-sync-next").onclick = () => { page++; render(); };
  document.addEventListener("bilikara:i18n", sync);
  window.BilikaraUserSync = {sync};
  sync();
})();
