// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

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
  const tr = (key, values) => t(`userSync.${key}`, values);
  let info = null, marker = "", busy = false, page = 0, choosing = false;
  // The row (or the whole list) that asks a question, the one whose action
  // runs, and the control that opened the dialog.
  let asked = null, running = null, openedBy = null;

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

  // Whether Remotes may read the merged account. The Host turns it off by
  // itself, and only an account that can be read can be shared.
  const share = byId("account-share-toggle"), rejected = byId("user-sync-rejected");
  let sharing = false;
  function syncCapacity() {
    const meta = state.data && state.data.user_sync, stats = scoped(), key = stats ? "capacityStats" : "capacity";
    const full = Boolean(meta && meta.enabled && (stats ? meta.stats_v2_full : meta.singer_capacity_reached));
    ["pick","roster"].forEach(place => {
      const el = byId("user-sync-" + place + "-capacity");
      el.hidden = !full;
      if (el.dataset.i18n !== "userSync." + key) { el.dataset.i18n = "userSync." + key; el.textContent = tr(key); }
    });
  }
  // Why new songs wait on this device although nothing failed: records stay
  // readable, and deletions and new names go on. A full service comes before the
  // day's writes, which are free again at a known time. A deletion may have to wait
  // for that time as well, and hides the account meanwhile: then that is said.
  // It stays true while the account is read again (unavailable) after a deletion.
  // Returns the name of the text and its values, or null.
  function sendWait() {
    const meta = state.data && state.data.user_sync;
    if (!scoped() || !meta || !meta.enabled || !["ready", "deleting", "unavailable"].includes(meta.stats_v2_status)) return null;
    const until = meta.stats_v2_paused_until, paused = until > Date.now(), deleting = meta.stats_v2_status === "deleting";
    if (paused && (deleting || !meta.stats_v2_storage_full)) return [deleting ? "pausedDeleting" : "paused", {time:clockTime(until)}];
    return meta.stats_v2_storage_full ? ["storageFull", {}] : null;
  }
  // This device's time, up to the next full minute; the day only if it is not today.
  function clockTime(ms) {
    const at = new Date(Math.ceil(ms / 60000) * 60000), today = at.toDateString() === new Date().toDateString();
    return at.toLocaleString(activeLocale(), Object.assign({hour:"2-digit", minute:"2-digit"}, today ? {} : {month:"short", day:"numeric"}));
  }
  let pauseTimer = 0;
  function syncPaused() {
    const wait = sendWait(), text = wait ? tr(wait[0], wait[1]) : "";
    ["user-sync-paused", "user-sync-list-paused"].forEach(id => {
      const el = byId(id);
      el.hidden = !text;
      if (el.textContent !== text) el.textContent = text;
    });
    clearTimeout(pauseTimer);
    // No snapshot tells that the time has come. The open statistics follow, too.
    if (wait && wait[1].time) pauseTimer = setTimeout(() => { syncPaused(); window.BilikaraPlayStats?.sync(state.data, state.data); },
      Math.min(state.data.user_sync.stats_v2_paused_until - Date.now(), 2 ** 31 - 1));
  }
  function syncShare() {
    const meta = state.data && state.data.user_sync, access = scoped() && state.data.capabilities.stats_v2;
    const enabled = Boolean(access && meta && meta.enabled);
    byId("user-sync-everyone").hidden = !access || byId("user-sync-actions").hidden;
    byId("account-share-setting").hidden = !enabled;
    const on = Boolean(enabled && meta.allow_remote_account_records);
    share.disabled = sharing || !(enabled && (access.account || on));
    if (!sharing) share.checked = on;
    // The records dialog says it too; it stays until a later deletion is accepted.
    const text = enabled && meta.erase_rejected ? tr("eraseRejected") : "";
    rejected.hidden = !text;
    if (rejected.textContent !== text) rejected.textContent = text;
  }
  share.onchange = async () => {
    if (sharing) return;
    const message = byId("user-sync-message");
    sharing = share.disabled = true;
    share.setAttribute("aria-busy", "true");
    message.textContent = "";
    try {
      await apiPost("/api/user-sync", {action:"remote_account_records", generation:state.data.user_sync.generation,
        enabled:share.checked, expected_access_revision:state.data.capabilities.stats_v2.access_revision});
      await fetchState();
    } catch (error) {
      const reason = REASONS[error && error.code];
      message.textContent = reason ? sentences([[reason], ["later"]]) : tr("failed");
      // The switch shows what the Host has, also after a lost answer.
      try { await fetchState(); } catch (_) { /* The next state tells. */ }
    } finally {
      sharing = false;
      share.removeAttribute("aria-busy");
      sync();
    }
  };

  allowNames.onchange = () => saveNames(allowNames, allowNames.checked, false);
  for (const key of ["no", "yes", "close"]) {
    const el = byId("remote-names-" + key);
    el.onclick = () => saveNames(el, key === "yes", true);
  }
  prompt.addEventListener("cancel", event => {
    event.preventDefault();
    byId("remote-names-close").click();
  });

  // Account commands answer with a reason (docs/user-sync.md, v1 management
  // errors). Every reason has a sentence; anything else keeps the general one.
  const REASONS = {
    backoff: "errorOffline", user_sync_rate_limited: "errorBusy", user_sync_network: "errorNetwork",
    user_sync_timeout: "errorTimeout", user_sync_invalid_data: "errorData", user_sync_rejected: "errorRejected",
    user_sync_changed: "errorChanged", user_sync_delete_pending: "unsure",
    user_sync_delete_busy: "errorDeleteBusy", user_sync_save_failed: "errorSave",
    access_changed: "errorOutdated", revision_changed: "errorOutdated", account_unavailable: "errorUnavailable", already_bound: "errorBound", session_users_changed: "errorUsers",
    deletion_pending: "errorDeletionPending", account_not_read: "errorUnavailable", use_account_stats: "errorOutdated",
  };
  const CHANGED = "user_sync_changed";
  // The button that opens a question, and what its answer sends.
  const ACTIONS = {remove:"delete", clear:"clear"};
  const usesCloud = action => ["delete", "clear", "restore"].includes(action);
  // What the page says now; the deletion whose result is not known; and until
  // when to wait. Only the service's own limit concerns deletions; the Host's
  // wait after a lost connection holds reading the cloud alone.
  // A notice has two places. `parts` is about this page's own action and comes
  // first; when it answers that action (`direct`), nothing else replaces it.
  // `other` is about another deletion and changes with that one alone.
  let notice = null, unsure = null, hold = null, holdTimer = 0;
  // What a finished action came to, in case another result needs it beside it;
  // and the account state that an answer called outdated.
  let outcome = null, stale = "";
  // The Host numbers the deletions of one login (delete_id) and says what
  // became of the last one (delete_state). `deletions` keeps what this page
  // saw of each number, also while an action runs. Without a number, as from
  // an older Host, a state says nothing about any deletion.
  // `outdated` is a list from before the last result.
  let deletions = {}, outdated = false;
  // With the scoped statistics a singer is in the merged account, in the older
  // records or in both. `stats_erase` deletes in both and answers at once; the
  // Host does several one after the other. `erasing` is what this page asked
  // for until a list after the last one tells what became of it (settleStats),
  // `leaving` the names that go: their older half may stay in the list a moment longer.
  // `statsMark` is what the list depends on in the snapshot, `reads` its last read.
  let erasing = [], leaving = new Set(), statsMark = "", reads = 0, againTimer;
  const limitNote = byId("user-sync-limit"), standingNote = byId("user-sync-standing"), waitNote = byId("user-sync-waiting");
  const statsOf = () => (info && info.stats_v2) || null;
  const statsStatus = () => state.data && state.data.user_sync && state.data.user_sync.stats_v2_status;
  // The names are known: the account can be read, or the Host still lists them for more deletions.
  const listed = stats => Boolean(stats.ready || stats.deletion);
  const clearing = stats => Boolean(stats.deletion && stats.deletion.clear);
  const underway = status => status === "deleting" || status === "blocked";
  const BRIEF_MS = 6000;
  const numberOf = data => data && Number.isSafeInteger(data.delete_id) && data.delete_id > 0 ? data.delete_id : 0;
  const lastNumber = () => numberOf(state.data && state.data.user_sync);
  const numbered = () => Number.isSafeInteger(state.data.user_sync.delete_id) || Object.keys(deletions).length > 0;
  const recordOf = number => deletions[number] || (deletions[number] = {});
  const ended = result => result === "removed" || result === "kept";
  const stateOf = target => target && target.number ? recordOf(target.number).state : undefined;
  function note(data) {
    const number = numberOf(data), result = number && data.delete_state;
    if (!ended(result) && result !== "pending") return;
    const record = recordOf(number);
    // The older half of a deletion in the merged account: that one is told as a whole.
    if (underway(statsStatus())) record.told = true;
    if (result === "pending") record.opened = true;
    // Answers and states cross; what has ended does not open again.
    if (!ended(record.state)) record.state = result;
  }

  const place = () => dialog.open ? feedback : byId("user-sync-message");
  const sentence = ([key, values = {}]) => t(`userSync.${key}`, typeof values.name === "function" ? Object.assign({}, values, {name:values.name()}) : values);
  const sentences = parts => parts.map(part => typeof part === "function" ? part() : sentence(part)).join(state.language === "en" ? " " : "");
  // Another window may have asked for it: then there is no name to give.
  const aboutUnsure = key => [key + (unsure.clear ? "Clear" : unsure.name ? "" : "Any"), {name:unsure.label}];
  const secondsLeft = () => hold ? Math.max(0, Math.ceil((hold.until - performance.now()) / 1000)) : 0;
  const blocked = action => usesCloud(action) && secondsLeft() > 0 && (action === "restore" || !hold.reads);
  function noticeText(seconds) {
    // While the Host checks by itself, nobody has to.
    const checking = notice.checking = notice.end === "check" && stateOf(unsure) === "pending";
    const parts = notice.parts.map(([key, values]) => [checking ? key.replace(/^unsure/, "checking") : key, values]);
    const other = notice.other ? [notice.other] : [];
    if (seconds) {
      const time = seconds < 100 ? t("userSync.seconds", {seconds})
        : t("userSync.minutes", {minutes:Math.floor(seconds / 60), seconds:seconds % 60});
      parts.push(["wait", {time}]);
    } else if (notice.end === "check") {
      if (!checking) parts.push([dialog.open ? "checkHere" : "checkOutside"]);
    } else if (notice.end) parts.push([notice.end]);
    return sentences(parts.concat(other));
  }
  function paint(still) {
    if (!notice) return;
    const el = notice.place = place(), seconds = notice.waits ? secondsLeft() : 0;
    el.classList.toggle("is-error", Boolean(notice.error));
    notice.counter = null;
    // One write, so that a screen reader hears the result and nothing before it.
    if (!seconds) el.textContent = noticeText(0);
    else {
      // The live region says the wait once; only the visible copy counts down.
      const spoken = document.createElement("span"), counter = document.createElement("span");
      spoken.className = "user-sync-spoken";
      counter.setAttribute("aria-hidden", "true");
      spoken.textContent = counter.textContent = noticeText(seconds);
      el.textContent = "";
      el.append(spoken, counter);
      notice.counter = counter;
    }
    // A result shown for a while: painting it again does not prolong it.
    if (notice.brief && !notice.timer) {
      const shown = notice;
      shown.timer = setTimeout(() => {
        if (notice !== shown) return;
        shown.place.textContent = "";
        forget();
        standing();
      }, BRIEF_MS);
    }
    if (dialog.open && !still) (checkRow.hidden ? feedback : checkRow).scrollIntoView({block:"nearest"});
  }
  function forget() {
    notice = null;
    feedback.classList.remove("is-error");
    byId("user-sync-message").classList.add("is-error");
  }
  // A wait stops an action wherever its button is, and nothing else in the
  // dialog can be started while one runs.
  function applyLocks() {
    [...content.querySelectorAll("button"), byId("user-sync-clear"), check, byId("user-sync-restore")].forEach(el => {
      el.disabled = el.getAttribute("aria-busy") === "true" || blocked(el.dataset.syncAction) || (busy && dialog.contains(el))
        || (el.dataset.i18n === "userSync.rename" && Boolean(statsOf()) && underway(statsOf().status))
        || (el.id === "user-sync-clear" && Boolean(statsOf()) && (!listed(statsOf()) || clearing(statsOf())));
    });
  }
  function countDown() {
    clearTimeout(holdTimer);
    if (!hold) return;
    const seconds = secondsLeft();
    if (seconds) {
      if (notice && notice.counter) notice.counter.textContent = noticeText(seconds);
      holdTimer = setTimeout(countDown, (hold.until - performance.now()) % 1000 + 5);
      return;
    }
    // The actions come back; nothing is sent again by itself.
    const waited = notice && notice.waits, reads = hold.reads;
    hold = null;
    if (waited) {
      if (notice.about) {
        // What became of the own deletion stays.
        if (!reads) nothingDeleted();
        notice.waits = false;
      } else notice = unsure ? null : {parts:[["waitOver"]], other:notice.other};
      place().textContent = "";
    }
    standing();
  }
  // A wait and an unknown result stay in view while they last, on whichever
  // of the two pages is open.
  function standing() {
    // What the dialog said ends with it. A state may arrive after close() and
    // before the close event, so this does not wait for the event.
    if (!dialog.open && notice && notice.place === feedback) forget();
    // The Host waited to check a deletion that has ended.
    if (hold && (hold.reason === "errorDeleteBusy" ? wayFree(hold.known) : hold.reason === "unsure" && !unsure)) {
      hold = null;
      clearTimeout(holdTimer);
      if (notice && notice.counter && !notice.about) { forget(); place().textContent = ""; }
    }
    checkRow.hidden = !unsure || choosing;
    applyLocks();
    if (busy || savingNames || (dialog.open && choosing) || place().textContent) return;
    if (!notice && unsure) notice = {parts:[aboutUnsure("unsure")], end:"check", waits:true};
    else if (!notice && hold && !(hold.reads && dialog.open)) notice = {parts:[[hold.reason]], waits:true, error:true};
    paint();
  }
  // What the Host found out by itself, once for each deletion. An earlier one
  // than the last has ended too, but only the records show how.
  function conclude(result) {
    const view = info && info.view, removed = result === "removed";
    const others = removed && unsure.name && view ? sameNames(view, unsure.name).filter(singer => singer.singer_id !== unsure.id).length : 0;
    const part = others ? ["deletedOne", {name:unsure.name, count:others}] : result ? settled(result) : ["checkedAny"];
    if (outcome && !(notice && notice.direct)) notice = {parts:[outcome], direct:true};
    // Beside the own answer only a known end counts.
    if (notice && notice.direct) notice.other = result ? part : null;
    else {
      const other = notice && notice.other;
      notice = {parts:[part], other, brief:removed && !other, own:true};
    }
    settledNow();
  }
  // Of several deletions only the latest is told.
  const tellUpTo = number => Object.keys(deletions).forEach(key => { if (Number(key) <= number) deletions[key].told = true; });
  function settledNow() {
    tellUpTo(unsure.number);
    unsure = null;
    checkRow.hidden = true;
    refreshList();
  }
  // The deletions of this account state that had ended when a request left.
  // One of them cannot be what refused it.
  const endedSoFar = stamp => ({stamp, last:Math.max(0, ...Object.keys(deletions).map(Number).filter(key => ended(deletions[key].state)))});
  const wayFree = known => {
    const last = lastNumber();
    return known.stamp === marker && last > known.last && ended(recordOf(last).state);
  };
  function nothingDeleted() {
    notice.parts = [["notDeleted" + (notice.about.clear ? "Clear" : ""), {name:notice.about.label}]];
    notice.end = "tryAgain"; notice.refused = null;
  }
  // The deletion in the way has ended: the refused one is possible now. A wait
  // for reading the cloud matters to a refusal only while something is open.
  function release() {
    const freed = Boolean(notice && notice.refused && wayFree(notice.refused));
    if (freed) nothingDeleted();
    if (notice && notice.about) notice.waits = !hold || !hold.reads || Boolean(unsure) || Boolean(notice.refused);
    return freed;
  }
  // A deletion without an answer has no number. Once the Host is done with a
  // later one than before, the records show what became of it.
  async function look(last) {
    const target = unsure, stamp = marker, seen = info;
    target.looked = last;
    let result;
    try { result = await load(); } catch (_) {
      if (stamp === marker && !busy && unsure === target && release()) paint(asked);
      return;
    }
    if (stamp !== marker || unsure !== target || !result.enabled) return;
    if (busy || info !== seen) {
      // An action came between; the records are read again after it.
      target.looked = undefined;
      follow();
      return;
    }
    info = result;
    recordOf(last).told = true;
    const mine = notice && notice.direct ? notice : null;
    settle(result.view, last);
    if (mine) { mine.other = notice.parts[0]; notice = mine; release(); }
    else { notice.own = true; notice.brief = !/^checkedKept/.test(notice.parts[0][0]); }
    checkRow.hidden = true;
    if (asked !== content) render(true);
    paint(asked);
    if (dialog.open && adrift()) byId("user-sync-close").focus({preventScroll:true});
  }
  // Brings the notice up to what is known; the caller shows it once.
  function catchUp() {
    const last = lastNumber();
    let said = false;
    if (!unsure || unsure.since === undefined) {
      if (unsure && (ended(stateOf(unsure)) || last > (unsure.number || 0))) {
        conclude(ended(stateOf(unsure)) ? stateOf(unsure) : undefined);
        said = true;
      }
      // One that this page saw open, asked for in another window.
      const other = unsure ? 0 : Math.max(0, ...Object.keys(deletions).map(Number).filter(key => deletions[key].opened && !deletions[key].told));
      if (other) {
        unsure = {number:other};
        if (ended(stateOf(unsure)) || last > other) { conclude(ended(stateOf(unsure)) ? stateOf(unsure) : undefined); said = true; }
        else if (notice && notice.own) {
          // A new deletion replaces the result of the one before.
          if (notice.place) notice.place.textContent = "";
          forget();
          said = false;
        }
      }
    }
    return release() || said;
  }
  function follow() {
    // After a changed account state only the word to open again counts, and
    // the old state has nothing more to say.
    if (busy || (notice && notice.changed) || stale === marker) return;
    const atCheck = document.activeElement === check, last = lastNumber();
    if (unsure && unsure.since !== undefined) {
      if (last > unsure.since && last !== unsure.looked && ended(recordOf(last).state)) look(last);
      return;
    }
    const said = catchUp();
    if (!said && !(notice && notice.place && notice.end === "check" && !notice.checking && stateOf(unsure) === "pending")) return;
    if (dialog.open && choosing) return;
    // Nothing scrolls away from a question that is being answered.
    paint(asked);
    if (atCheck && checkRow.hidden) byId("user-sync-close").focus({preventScroll:true});
  }
  function explain(error) {
    const code = error && error.code, action = error && error.syncAction;
    const seconds = error && error.payload && error.payload.retry_after_seconds;
    const removes = action === "delete" || action === "clear";
    // Without an answer the Host may have done it all the same.
    const silent = removes && code !== CHANGED && !error.payload;
    const reason = silent ? "unsure" : REASONS[code] || "failed";
    if (Number.isSafeInteger(seconds) && seconds > 0) {
      hold = {until:performance.now() + seconds * 1000, reason, reads:code !== "user_sync_rate_limited", known:error.syncEnded};
    }
    if (code === CHANGED) {
      notice = {parts:[[reason]], changed:true};
      stale = error.syncStamp || "";
      unsure = hold = null; deletions = {}; outdated = false;
      if (dialog.open && !choosing) dialog.close();
      Promise.resolve(fetchState()).catch(() => {});
    } else {
      const target = error.syncTarget;
      if (target && target.number) recordOf(target.number).told = true;
      // First what became of other deletions meanwhile; it goes beside the
      // answer, which is written with it at once.
      if (!(unsure && target && target.number && unsure.number === target.number)) catchUp();
      const other = notice && notice.own && notice.parts[0][0] !== "checkedAny" ? notice.parts[0] : null;
      notice = null;
      if (reason === "unsure" || (reason === "errorSave" && removes && (target.number || !numbered()))) {
        if (removes || !unsure) {
          // The Host settles an earlier deletion before it starts another.
          if (unsure && unsure.number !== target.number) refreshList();
          unsure = target;
          if (silent) unsure.since = error.syncSince;
        }
        if (ended(stateOf(unsure))) conclude(stateOf(unsure));
        else notice = {parts:[aboutUnsure("unsure")], end:"check", waits:true};
        if (reason === "errorSave") { notice.parts.unshift([reason]); notice.error = true; }
        if (reason === "errorSave" || other) notice.brief = false;
        notice.other = other;
      } else {
        const unsaved = reason === "errorSave" && removes;
        notice = {parts:[unsaved ? ["notSaved" + (target.clear ? "Clear" : ""), {name:target.label}] : [reason]], other, about:removes ? target : null, direct:true, waits:true, error:true};
        if (reason !== "failed" && reason !== "errorBound") notice.end = reason === "errorRejected" ? "tryAgain" : code === "access_changed" && action === "stats_erase" ? "chooseAgain" : "later";
        notice.refused = reason === "errorDeleteBusy" ? error.syncEnded : null;
        if (unsure && usesCloud(action)) {
          // This one was started, so the earlier one has ended.
          if (removes && target.number > (unsure.number || 0)) settledNow();
          // The refusal itself says it of one without a name.
          else if (!notice.refused || unsure.name || unsure.clear) notice.other = aboutUnsure("stillUnsure");
        }
        release();
      }
    }
    checkRow.hidden = !unsure || choosing;
    paint();
    countDown();
  }
  const plain = name => name.normalize("NFC").trim();
  const sameNames = (view, name) => view.singers.filter(singer => plain(singer.display_name) === plain(name));
  // One of several profiles with a name went: say so, and how many are left.
  const deletedOne = (view, name) => ["deletedOne", {name, count:sameNames(view, name).length}];
  // What the Host says about it, or else what the records show.
  const settled = result => result === "kept" && unsure.clear ? ["keptClear"] : aboutUnsure(result === "kept" ? "checkedKept" : "checkedGone");
  // The Host settles an earlier deletion before it answers any of these.
  function settle(view, number) {
    if (!unsure || !view) return;
    let result = stateOf(unsure);
    if (result === "pending") {
      if (number <= unsure.number) return;
      result = undefined; // It ended before the later one began; the records show how.
    }
    if (unsure.number) recordOf(unsure.number).told = true;
    if (result === "kept" || (result && !unsure.name)) {
      notice = {parts:[settled(result)]};
      unsure = null;
      return;
    }
    // Records may have come since; they do not undo what the Host said.
    const kept = !result && (unsure.clear ? ["singers", "songs", "favlists", "sources"].some(kind => view[kind].length)
      : view.singers.some(singer => singer.singer_id === unsure.id));
    const others = !kept && unsure.name && sameNames(view, unsure.name).filter(singer => singer.singer_id !== unsure.id).length;
    notice = {parts:[others ? ["deletedOne", {name:unsure.name, count:others}] : unsure.clear || unsure.name ? aboutUnsure(kept ? "checkedKept" : "checkedGone") : ["checkedAny"]]};
    unsure = null;
  }
  const usable = nodes => nodes.find(node => node && node.isConnected && !node.disabled && node.offsetParent);
  const adrift = () => {
    const now = document.activeElement;
    return !now || now === document.body || now === dialog || now.disabled || !now.offsetParent;
  };
  // Where a finished or cancelled action leaves the keyboard: at the button
  // that began it, else in the same row, else at Close or the settings page.
  function home(origin) {
    const row = origin && [...content.children].find(node => node.syncKey && node.syncKey === origin.row.syncKey);
    // Without its row there is no button to return to: the same one elsewhere
    // belongs to another profile.
    const from = origin && origin.row === content ? dialog : row;
    return [from && from.querySelector(`[data-i18n="userSync.${origin.key}"]`),
      ...(row ? row.querySelectorAll("button") : []), byId("user-sync-close"), byId("user-sync-manage")];
  }
  function keepFocus(el, known, origin) {
    const fresh = unsure && unsure !== known;
    // Whoever moved on while the action ran keeps their place.
    if (!adrift() && !(fresh && document.activeElement === el)) return;
    const target = usable([unsure && check, el, ...home(origin)]);
    if (target) target.focus({preventScroll:true});
  }
  dialog.addEventListener("close", () => {
    if (dialog.open) return;
    asked = null;
    feedback.textContent = "";
    standing();
    const target = adrift() && usable([openedBy, byId("user-sync-manage")]);
    if (target) target.focus({preventScroll:true});
  });

  function button(key, parent, action, destructive) {
    const el = document.createElement("button");
    el.type = "button";
    // Beside a record the actions are the pills of every list row.
    el.className = "toolbar-button" + (parent.className === "user-sync-actions" ? " settings-tool-button" : "") + (destructive ? " action-destructive" : "");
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
    if (!response.ok || !envelope.ok) throw Object.assign(Error(), {code:envelope.code, payload:envelope});
    return envelope.data;
  }
  async function guard(el, work) {
    if (busy || el.disabled || blocked(el.dataset.syncAction)) return;
    busy = true;
    const caption = el.querySelector(".settings-tool-button") || el;
    const label = caption.textContent;
    const focused = document.activeElement === el, known = unsure;
    running = content.contains(el) ? el.closest(".user-sync-row") || content : null;
    const origin = running && running.syncOrigin;
    el.disabled = true;
    el.setAttribute("aria-busy", "true");
    caption.textContent = tr("busy");
    feedback.textContent = "";
    byId("user-sync-message").textContent = "";
    forget();
    outcome = null;
    applyLocks();
    if (dialog.open) content.setAttribute("aria-busy", "true");
    try { await work(); }
    catch (error) { explain(error); }
    finally {
      content.removeAttribute("aria-busy");
      running = null;
      el.disabled = false;
      el.removeAttribute("aria-busy");
      caption.textContent = caption.dataset.i18n ? t(caption.dataset.i18n) : label;
      busy = false;
      sync();
      outcome = null;
      if (outdated) refreshList();
      if (focused) keepFocus(el, known, origin);
    }
  }
  // Which account state the page shows: another epoch is another state even
  // when its generation happens to have the same number.
  const present = () => {
    const meta = state.data && state.data.user_sync;
    return JSON.stringify([state.data && state.data.state_epoch, meta && meta.generation]);
  };
  function sync() {
    const meta = state.data && state.data.user_sync;
    const code = meta && meta.status || "unconfigured";
    const stamp = present();
    if (stamp !== marker) {
      const open = erasing.length > 0;
      marker = stamp; info = null; erasing = []; leaving.clear(); outdated = false; deletions = {}; stale = "";
      if (turningOff()) closeConfirm();
      if (dialog.open) dialog.close();
      unsure = hold = null;
      clearTimeout(holdTimer);
      if (!notice || !notice.changed) {
        feedback.textContent = byId("user-sync-message").textContent = "";
        forget();
        // Another Host run or account names nobody whom this page could compare.
        if (open && meta && meta.enabled) notice = {parts:[["eraseUnknown"]], direct:true};
      } else notice.place = null; // Why the dialog closed is said outside it.
    }
    if (stale !== stamp) note(meta);
    const enabled = Boolean(meta && meta.enabled);
    syncRemoteNames(meta, enabled, stamp);
    // The account itself syncs, but the songs of an upgraded library wait.
    const said = meta && meta.stats_v2_status === "unsupported" && ["ready","pending","retry"].includes(code) ? "unsupported" : code;
    const label=tr(said);
    if (status.dataset.syncStatus !== said) status.dataset.syncStatus = said;
    if (status.textContent !== label) status.textContent = label;
    byId("user-sync-actions").hidden = !enabled && code !== "disabled";
    byId("user-sync-toggle").hidden = !enabled && code !== "disabled";
    const toggle=byId("user-sync-toggle").firstElementChild, action=tr(enabled ? "disable" : "enable");
    if (!busy && toggle.textContent !== action) toggle.textContent = action;
    ["manage","restore","pick","roster"].forEach(key => { byId("user-sync-" + key).hidden = !enabled; });
    follow();
    standing();
    askTurnOff();
    followStats();
  }
  const scoped = () => Boolean(state.data && state.data.capabilities && state.data.capabilities.stats_v2);
  // Every snapshot, also one that redraws nothing.
  function followStats() {
    syncShare(); syncCapacity(); syncPaused();
    const access = scoped() ? state.data.capabilities.stats_v2 : {};
    const seen = JSON.stringify([access.access_revision, access.account_revision, statsStatus()]);
    if (seen === statsMark || marker !== present()) return;
    statsMark = seen;
    if (erasing.length || (dialog.open && (statsOf() || scoped()))) refreshList();
  }
  // Turning sync off drops what the service has not confirmed (docs/user-sync.md),
  // so that is asked first. An older Host does not say how much it is.
  const unsent = () => {
    const count = state.data.user_sync.unsent_songs;
    return Number.isSafeInteger(count) && count > 0 ? count : 0;
  };
  const turningOff = () => state.confirmIntent && state.confirmIntent.type === "user-sync-off";
  // Songs may arrive or finish uploading while the question is open.
  function askTurnOff() {
    if (!turningOff()) return;
    const count = unsent();
    state.confirmIntent.message = count ? t("userSync.confirmOff", {count}) : tr("nothingUnsent");
    state.confirmIntent.primaryLabel = tr(count ? "disableAnyway" : "disable");
    renderConfirmPopover();
  }
  async function command(action, fields) {
    const stamp = present(), epoch = state.data.state_epoch, id = fields && fields.singer_id;
    const singer = id && info && info.view && info.view.singers.find(row => row.singer_id === id);
    const context = {syncAction:action, syncStamp:stamp, syncSince:lastNumber(), syncEnded:endedSoFar(stamp), syncTarget:{id, clear:action === "clear", name:singer ? singer.display_name : "", label:singer ? profileLabel(singer) : ""}};
    const changed = () => Object.assign(Error(), context, {code:CHANGED});
    const removes = action === "delete" || action === "clear";
    // A list from before the scoped statistics: this would change the older half
    // alone, and the question does not say what goes along.
    if ((removes || action === "rename") && scoped() && !statsOf()) {
      outdated = true; asked = null;
      throw Object.assign(Error(), context, {code:"access_changed", payload:{}});
    }
    let result, failure;
    // The statistics drop their old numbers now, not when a snapshot says so.
    if (removes) window.BilikaraPlayStats?.deleting(true);
    try {
      result = await apiPost("/api/user-sync", Object.assign({
        action, generation: state.data.user_sync.generation
      }, fields || {}));
    } catch (error) { failure = error || Error(); outdated = outdated || failure.code === "use_account_stats"; }
    finally { if (removes) window.BilikaraPlayStats?.deleting(false); }
    // Then the first sentence already tells what the Host does about it.
    if (usesCloud(action)) try { await fetchState(); } catch (_) { /* The next state tells. */ }
    if (failure) {
      if (stamp !== present()) throw changed();
      context.syncTarget.number = numberOf(failure.payload);
      throw Object.assign(failure, context);
    }
    // The answer belongs to an earlier account or switch position; the page
    // shows the present records when it is opened again. Only the switch
    // itself moves the generation on, and never the epoch.
    const own = action === "toggle" && epoch === state.data.state_epoch && result.generation === state.data.user_sync.generation;
    if (stamp !== present() && !own) throw changed();
    info = result;
    const again = unsure && unsure.id === id && Boolean(unsure.clear) === (action === "clear");
    if (usesCloud(action)) {
      note(result);
      // What this answer says needs no second word.
      if (numberOf(result) && action !== "restore") recordOf(numberOf(result)).told = true;
      settle(result.view, numberOf(result));
      if (notice) notice.direct = true;
    }
    if (!again && result.view) outcome = finished(action, singer, result.view);
    // The list shows it; a word is needed beside another one, or for a name
    // that is still there.
    if (outcome && (notice || outcome[0] === "deletedOne")) {
      notice = {parts:[outcome], other:notice && notice.parts[0][0] !== "checkedAny" ? notice.parts[0] : null, direct:true};
    }
    return result;
  }
  function finished(action, singer, view) {
    if (action === "clear") return ["singers", "songs", "favlists", "sources"].some(kind => view[kind].length) ? null : ["checkedGoneClear"];
    if (action !== "delete" || !singer || view.singers.some(row => row.singer_id === singer.singer_id)) return null;
    return sameNames(view, singer.display_name).length ? deletedOne(view, singer.display_name) : ["checkedGone", {name:singer.display_name}];
  }
  // Singers and records of the merged account. A handle goes with the access
  // revision of its list, also when the page has read another one since. A
  // refusal always reads a new list.
  async function manage(action, access, fields) {
    const stamp = present(), erases = action === "stats_erase", context = {syncAction:action, syncStamp:stamp};
    let result, failure;
    if (erases) window.BilikaraPlayStats?.deleting(true);
    try {
      result = await apiPost("/api/user-sync", Object.assign({action, confirmed:true,
        generation:state.data.user_sync.generation, expected_access_revision:access}, fields));
    } catch (error) { failure = error || Error(); }
    finally { if (erases) window.BilikaraPlayStats?.deleting(false); }
    if (erases) try { await fetchState(); } catch (_) { /* The next state tells. */ }
    if (stamp !== present()) throw Object.assign(Error(), context, {code:CHANGED});
    if (failure) {
      outdated = true;
      if (running) running.syncRefused = true;
      throw Object.assign(failure, context);
    }
    info = result;
  }
  async function erase(singer) {
    const refs = singer ? [singer.stats.ref] : statsOf().profiles.map(row => row.ref);
    const one = singer ? {refs, name:singer.display_name, label:profileLabel(singer)} : {refs, clear:true};
    try {
      await manage("stats_erase", singer ? singer.access : info.access_revision,
        singer ? {kind:"profile", key:singer.singer_id} : {kind:"account", confirm_clear:true});
    } catch (error) {
      if (error.code || error.payload) throw error;
      // Without an answer the Host may have taken it on all the same: the next list tells.
      one.lost = true;
      notice = {parts:[singer ? ["checking", {name:one.label}] : ["checkingClear"]], direct:true, lost:true};
      paint();
    }
    erasing = erasing.filter(old => old.clear || one.clear || old.refs[0] !== refs[0]).concat(one);
    if (!one.lost) settleStats();
  }
  async function renameSinger(singer, name) {
    await manage("stats_rename", singer.access, {profile:singer.singer_id, display_name:name, expected_profile_rev:singer.stats.profile_rev});
    // The account decides about a name that it already knows.
    const now = people().find(row => row.singer_id === singer.singer_id);
    if (now && plain(now.display_name) !== plain(name)) notice = {parts:[["renameSent"]], direct:true, renames:{id:singer.singer_id, name}};
  }
  // What a new list says about the last request here. True when there is a word for it.
  function settleStats() {
    const stats = statsOf();
    if (!stats) return false;
    if (notice && notice.renames) {
      const {id, name} = notice.renames, now = people().find(row => row.singer_id === id);
      if (!now || plain(now.display_name) === plain(name) || stats.rename_conflict) {
        if (notice.place) notice.place.textContent = "";
        forget();
      }
    }
    if (!erasing.length || !sameRun()) return false;
    const rows = new Map(stats.profiles.map(row => [row.ref, row])), lost = erasing.some(one => one.lost);
    // One without an answer was taken on if the list has it as going or waiting.
    erasing.forEach(one => { if (one.lost && (one.clear ? clearing(stats) : (rows.get(one.refs[0]) || {}).deletion)) one.lost = false; });
    const there = one => one.refs.some(ref => rows.has(ref));
    if (lost && notice && notice.lost && !erasing.some(one => one.lost)) {
      if (notice.place) notice.place.textContent = "";
      forget();
    }
    // The list tells the end of all of them at once, when it can be read again.
    const over = !listed(stats) ? [] : stats.deletion ? erasing.filter(one => one.lost && there(one)) : erasing;
    if (!over.length) return false;
    erasing = erasing.filter(one => !over.includes(one));
    notice = outcomeOf(over, stats, rows);
    return Boolean(notice);
  }
  // A handle changes with every access revision; `ref` stays with a singer for as
  // long as this Host runs with this account. A list of the present snapshot's own
  // revision is of that run: a new Host may answer before its snapshot arrives.
  const sameRun = () => marker === present() && scoped() && info.access_revision === state.data.capabilities.stats_v2.access_revision;
  // The one place that decides. Whoever is still in the list was not deleted. Who is
  // not was, if the Host had taken the deletion on: before that, a new singer here can
  // become one with a namesake of another device, under that one's mark. A name says
  // nothing: others may have it, or get it. The reason of one refusal alone is known.
  function outcomeOf(over, stats, rows) {
    if (over.some(one => one.refs.some(ref => !ref)) || stats.profiles.some(row => !row.ref)) return {parts:[["eraseUnknown"]], direct:true};
    const refused = stats.rejected || {}, parts = [], names = new Map();
    const kept = over.filter(one => one.refs.some(ref => rows.has(ref)) || (one.clear && refused.kind === "account"));
    const unsure = over.filter(one => one.lost && !kept.includes(one)), gone = over.filter(one => !one.lost && !kept.includes(one));
    if (gone.some(one => one.clear)) parts.push(["checkedGoneClear"]);
    else gone.forEach(one => names.set(plain(one.name), (names.get(plain(one.name)) || 0) + 1));
    names.forEach((number, name) => {
      const count = people().filter(row => plain(row.display_name) === name).length;
      parts.push(!count ? ["checkedGone", {name}] : number > 1 ? ["deletedSome", {name, number, count}] : ["deletedOne", {name, count}]);
    });
    // The line above the list has the reason of this one and stays.
    unsure.forEach(one => parts.push(one.clear ? ["eraseUnknown"] : ["eraseUnconfirmed", {name:one.label}]));
    // Of two namesakes nobody can tell whose reason it is.
    const meant = kept.filter(one => one.clear ? refused.kind === "account" : refused.kind === "profile" && plain(refused.label || "") === plain(one.name));
    // Nor whether it is of this request, if the answer got lost: the Host remembers earlier ones.
    const known = meant.length === 1 && !meant[0].lost && meant[0];
    const others = kept.filter(one => one !== known && !one.clear);
    if (known && !dialog.open) parts.push(refusal(stats));
    if (kept.some(one => one !== known && one.clear)) parts.push(["eraseRejectedClear"]);
    if (others.length) {
      const label = one => {
        const name = typeof one.label === "function" ? one.label() : one.label, now = rows.get(one.refs[0]).label;
        return plain(now) === plain(one.name) ? name : tr("keptRenamed", {name, now});
      };
      const quote = text => state.language === "ja" ? `「${text}」` : `“${text}”`;
      parts.push(others.length === 1 ? ["checkedKept", {name:() => label(others[0])}]
        : ["keptSeveral", {name:() => others.map(one => quote(label(one))).join(state.language === "en" ? ", " : "、")}]);
    }
    return parts.length ? {parts, direct:true, brief:!kept.length && !unsure.length} : null;
  }
  // The records may change hands while the page reads the new state.
  async function refresh(result) {
    await fetchState();
    if (info !== result) throw Object.assign(Error(), {code:CHANGED});
  }
  // Once the last deletion has ended, the Host reads the account again and has no
  // names meanwhile. The list stays as it is for that moment, ten seconds at most,
  // and then changes at once, together with the word about the deletion.
  let gapEnd = 0, gapTimer;
  function inGap(before, after) {
    if (!before || !before.deletion || !after || after.ready || after.deletion || after.status !== "unavailable") return false;
    gapEnd = gapEnd || performance.now() + 10000;
    return performance.now() < gapEnd;
  }
  // The list after a result that came by itself. An action that runs meanwhile
  // brings its own list or asks again when it ends.
  async function refreshList() {
    outdated = dialog.open || erasing.length > 0;
    if (!outdated || busy) return;
    const stamp = marker, seen = info, turn = ++reads;
    let result;
    clearTimeout(againTimer);
    try { result = await load(); } catch (_) {
      // No snapshot has to follow, and the page says that it is checking.
      if (erasing.some(one => one.lost)) againTimer = setTimeout(refreshList, 3000);
      return;
    }
    if (stamp !== marker || busy || turn !== reads || !(dialog.open || erasing.length)) return;
    clearTimeout(gapTimer);
    if (info === seen && result.enabled && inGap(seen && seen.stats_v2, result.stats_v2)) {
      gapTimer = setTimeout(refreshList, gapEnd - performance.now() + 5);
      return;
    }
    outdated = false; gapEnd = 0;
    if (info !== seen || !result.enabled) return;
    info = result;
    let said = settleStats();
    // The question about the whole list stands in its place.
    if (dialog.open && asked !== content && showList() && !feedback.textContent) {
      const word = ["singerChanged"];
      if (said) notice.parts.push(word); else notice = {parts:[word], direct:true, brief:true};
      said = true;
    }
    if (said) paint(asked);
  }
  function showList() {
    const at = document.activeElement, row = content.contains(at) && at.closest(".user-sync-row"), withdrawn = render(true);
    if (row && adrift()) {
      const target = usable(home({row, key:(at.dataset.i18n || "").replace("userSync.", "")}));
      if (target) target.focus({preventScroll:true});
    }
    return withdrawn;
  }
  function clear(el) { el.textContent = ""; }
  function showMemberChoices() {
    clear(memberSelect);
    const first = new Option(tr("profileName"), "");
    first.dataset.i18n = "userSync.profileName";
    memberSelect.add(first);
    if (choosing) {
      state.data.session_user_entries.forEach(member => {
        if (!info.bindings[member.id] && !(info.past_names || []).some(row => row.member === member.id)) memberSelect.add(new Option(member.name, member.id));
      });
    }
    byId("user-sync-member-label").hidden = memberSelect.options.length === 1;
  }
  // Asks in place of a row or of the whole list, one question at a time.
  function edit(row, question, action, submit, name) {
    if (asked && asked !== row && asked.syncFill) asked.syncFill();
    asked = row;
    clear(row);
    row.syncOrigin = {row, key:action};
    const label = document.createElement("label");
    const caption = document.createElement("span");
    caption.id = "user-sync-question";
    caption.dataset.i18n = "userSync." + question;
    caption.textContent = tr(question);
    label.appendChild(caption);
    row.appendChild(label);
    let input;
    if (name !== undefined) {
      input = document.createElement("input");
      input.className = "host-text-input";
      input.spellcheck = false;
      input.setAttribute("autocorrect", "off");
      input.value = name;
      row.classList.add("is-renaming");
      label.appendChild(input);
    }
    const answers = document.createElement("div");
    answers.className = "user-sync-actions user-sync-answers";
    row.appendChild(answers);
    const no = button("cancel", answers, () => {
      const origin = row.syncOrigin;
      asked = null;
      if (row.syncFill) row.syncFill(); else render();
      applyLocks();
      const target = usable(home(origin));
      if (target) target.focus({preventScroll:true});
    });
    const yes = button("confirm", answers, el => guard(el, async () => {
      await submit(input && input.value);
      running = null;
      render();
    }), question === "confirmDelete" || question === "confirmClear");
    const started = row === content ? byId("user-sync-clear") : row.syncStats ? null : {dataset:{syncAction:ACTIONS[action]}};
    if (started && usesCloud(started.dataset.syncAction)) yes.dataset.syncAction = started.dataset.syncAction;
    [no, yes].forEach(el => el.setAttribute("aria-describedby", "user-sync-question user-sync-target user-sync-effect"));
    applyLocks();
    (input || no).focus({preventScroll:!input});
  }
  // Text that carries values follows a language change in place.
  function live(el, text) {
    el.syncText = text;
    el.textContent = text();
    return el;
  }
  // A deletion in the merged account takes the older songs of that name along.
  // Nobody knows how many until the Host has read the account again.
  const songCount = singer => singer.stats ? singer.stats.plays === null ? null : singer.stats.plays + singer.stats.legacy_plays - sharedOlder(singer)
    : info.view.songs.filter(song => song.singer_id === singer.singer_id).length;
  // Everybody once: the singers of the merged account, then whoever is only in
  // the older records. While the account cannot be read, nobody can tell who
  // that is.
  function people() {
    const stats = statsOf();
    if (!stats) return info.view.singers;
    if (!info.people) {
      const names = new Set(stats.profiles.map(row => plain(row.label)));
      if (!underway(stats.status)) leaving.clear();
      stats.profiles.forEach(row => { if (row.deletion) leaving.add(plain(row.label)); });
      leaving.forEach(name => names.add(name));
      info.people = stats.profiles.map(row => ({singer_id:row.handle, display_name:row.label, last_used_at:row.last_used_at, access:info.access_revision, stats:row}))
        .concat(listed(stats) ? info.view.singers.filter(singer => !names.has(plain(singer.display_name))) : [])
        .sort((a, b) => (b.last_used_at || 0) - (a.last_used_at || 0));
    }
    return info.people;
  }
  const namesakes = singer => people().filter(row => plain(row.display_name) === plain(singer.display_name));
  // The older records know names only, so the Host counts those of one name for
  // each of its namesakes. They are named apart from everybody's own. A namesake
  // whose old name is still in the older records also has those of that name;
  // the number of any other one is what they share.
  function sharedOlder(singer) {
    if (!singer.stats || !singer.stats.legacy_plays) return 0;
    const same = namesakes(singer).filter(row => row.stats && row.stats.legacy_plays);
    const other = same.length > 1 && same.find(row => !row.stats.legacy_rename || row.stats.legacy_rename.renamed);
    return other ? other.stats.legacy_plays : 0;
  }
  // Profiles of one name are told apart by what people know: performances and
  // last use, to the second if the minute is the same, else their place here.
  function profileFacts(singer) {
    // A time from before this app is no time.
    const count = songCount(singer), time = singer.last_used_at >= Date.UTC(2020, 0) && singer.last_used_at;
    const same = namesakes(singer);
    const alike = unit => same.filter(other => songCount(other) === count && Math.floor((other.last_used_at || 0) / unit) === Math.floor((time || 0) / unit)).length > 1;
    const seconds = time && alike(60000), place = alike(1000) && {index:same.indexOf(singer) + 1, total:same.length};
    return () => [count !== null && t("userSync.performances", {count}), time && t("userSync.lastUsed", {
      time:new Date(time).toLocaleString(activeLocale(), Object.assign({year:"numeric", month:"2-digit", day:"2-digit", hour:"2-digit", minute:"2-digit"}, seconds ? {second:"2-digit"} : {}))
    }), place && t("userSync.sameName", place)].filter(Boolean).join(" · ");
  }
  function profileLabel(singer) {
    const facts = profileFacts(singer);
    return namesakes(singer).length > 1 ? () => singer.display_name + " · " + facts() : singer.display_name;
  }
  function describeDelete(row, singer) {
    const count = songCount(singer), facts = profileFacts(singer);
    const who = live(document.createElement("p"), () => singer.display_name + " · " + facts());
    const older = singer.stats && singer.stats.legacy_plays, shared = sharedOlder(singer), left = singer.stats && singer.stats.legacy_rename;
    const effect = live(document.createElement("p"), () => sentences([...(shared && count === 0 ? [] : [[count === null ? "deleteSongsAny" : count ? "deleteSongs" : "deleteNoSongs", {count}]]),
      ...(shared ? [["deleteSharedOlder", {count:shared}]] : older ? [["deleteOldNames"]] : []), ...(left && !left.renamed ? [["deleteOldName", {name:left.old_name}]] : []), [statsOf() ? "recordsReturn" : "deleteReturns"]]));
    who.id = "user-sync-target"; effect.id = "user-sync-effect";
    who.className = effect.className = "user-sync-delete-detail";
    row.firstChild.after(who, effect);
  }
  // The present member who has this name, if any.
  function memberOf(data, singer) {
    const row = (data.past_names || []).find(row => row.display_name === singer.display_name);
    return row && row.member || singer.singer_id && Object.keys(data.bindings || {}).find(key => data.bindings[key] === singer.singer_id) || undefined;
  }
  // The merged account also knows names that the older records do not have.
  // They have no singer_id, and the row in the answer names the member.
  async function choose(singer, member) {
    const who = singer.singer_id ? {singer_id:singer.singer_id} : {name:singer.display_name};
    const result = await command("bind", {...who, member, version:state.data.session_users_version});
    await refresh(result);
    renderRequesterSelect(state.data.session_users);
    const id = member || memberOf(result, singer);
    const option = Array.from(byId("requester-select").options).find(o => o.dataset.userId === id);
    if (option) {
      byId("requester-select").value = option.value;
      handleRequesterSelectionChange();
    }
    dialog.close();
  }
  function fill(row, kind, item) {
    const name = document.createElement("span");
    // Kept together: beside the text where there is room, else on a line below it.
    const actions = document.createElement("div");
    actions.className = "user-sync-actions";
    row.append(name, actions);
    if (kind === "singers") {
      const title = document.createElement("span");
      title.textContent = item.display_name;
      name.appendChild(title);
      if (!choosing) {
        const facts = live(document.createElement("span"), profileFacts(item));
        facts.className = "user-sync-meta";
        name.appendChild(facts);
        const more = (key, values) => {
          const line = live(document.createElement("span"), () => tr(key, values));
          line.className = "user-sync-meta";
          name.appendChild(line);
        };
        const shared = sharedOlder(item), renamed = item.stats && item.stats.legacy_rename;
        if (shared) more("sharedOlder", {count:shared});
        if (renamed && !renamed.renamed) more("oldNameKept", {name:renamed.old_name});
      }
      const stats = statsOf(), going = !choosing && item.stats && item.stats.deletion;
      if (going) {
        const running = going === "running" && stats.status !== "blocked";
        const mark = live(document.createElement("span"), () => tr(running ? "rowDeleting" : "rowWaiting"));
        mark.className = "user-sync-mark";
        actions.appendChild(mark);
        return;
      }
      if (choosing) {
        const bound = memberOf(info, item);
        button("use", actions, el => {
          if (memberSelect.value) {
            guard(el, () => choose(item, memberSelect.value));
            return;
          }
          const member = state.data.session_user_entries.find(u => u.name.normalize("NFC").trim() === item.display_name.normalize("NFC").trim());
          if (member && !bound) edit(row, "bind", "use", () => choose(item, member.id));
          else guard(el, () => choose(item, bound));
        });
      } else {
        button("rename", actions, () => edit(row, "rename", "rename",
          name => item.stats ? renameSinger(item, name) : command("rename", {singer_id:item.singer_id, name}), item.display_name));
        const remove = button("remove", actions, () => {
          edit(row, "confirmDelete", "remove", () => item.stats ? erase(item) : command("delete", {singer_id:item.singer_id}));
          describeDelete(row, item);
        }, true);
        // The older service has its own limits; the merged account waits by itself.
        if (!item.stats) remove.dataset.syncAction = "delete";
      }
    } else if (kind === "songs") {
      const singer = info.view.singers.find(s => s.singer_id === item.singer_id);
      name.textContent = [singer && singer.display_name, item.bvid + " P" + item.page, new Date(item.ended_at).toLocaleString(activeLocale())].join(" · ");
    } else {
      const id = item.media_id || item.source_uid;
      name.textContent = id;
      const action = kind === "favlists" ? "reimport" : "readd";
      button(action, actions, el => guard(el, async () => {
        await command(action, {id});
        feedback.textContent = tr("queued");
      }));
    }
  }
  // Whose deletion the service refused; the Host remembers the last one.
  function refusal(stats) {
    const {kind, label, reason} = stats.rejected || {};
    if (kind === "account") return ["eraseRejectedClear"];
    if (kind === "profile" && label) return [reason === "renamed" ? "eraseRejectedRenamed" : "eraseRejectedOne", {name:label}];
    return stats.erase_rejected && ["eraseRejected"];
  }
  const stuck = () => t("stats.v2.deleteBlocked", {section:tr("title"), action:tr("restore")});
  // Why there is no list: an account without records would say so instead.
  function absent(stats, kind) {
    if (kind !== "singers" && kind !== "songs") return null;
    // Everybody is listed until their turn comes; clearing takes the whole list.
    const all = clearing(stats);
    if (kind === "singers" && listed(stats) && !all) return null;
    if (stats.status === "blocked") return stuck;
    if (stats.status === "deleting") return () => tr(all ? "clearing" : "deleting");
    return kind === "singers" && !stats.ready ? () => tr("listUnavailable") : null;
  }
  // True when a question had to go because its singer is no longer the one it names.
  function render(keep) {
    if (!dialog.open || !info || !info.view || running === content) return false;
    // A row whose action runs comes back as it is; so does an open question
    // when only the list around it changed. It never leaves the page, so that
    // focus and unfinished input stay.
    const held = running || (keep === true ? asked : null);
    let next = held && held.parentNode === content ? held : null;
    asked = null; content.syncOrigin = null;
    const kind = choosing ? "singers" : tab.value;
    // Choosing lists each previous name once, of both records (Rust past_names); management lists every profile.
    const stats = choosing ? null : statsOf(), hidden = stats && absent(stats, kind);
    const rows = choosing ? (info.past_names || info.view.singers) : hidden ? [] : kind === "singers" ? people() : info.view[kind];
    const perPage = 30;
    page = Math.min(page, Math.max(0, Math.ceil(rows.length / perPage) - 1));
    [...content.childNodes].forEach(node => { if (node !== next) node.remove(); });
    byId("user-sync-title").dataset.i18n = choosing ? "userSync.past" : "userSync.manage";
    byId("user-sync-title").textContent = tr(choosing ? "past" : "manage");
    tab.hidden = choosing;
    byId("user-sync-clear").hidden = choosing;
    byId("user-sync-clear").dataset.syncAction = stats ? "" : "clear";
    const songsTab = tab.querySelector('[value="songs"]');
    songsTab.dataset.i18n = stats ? "userSync.songsOld" : "userSync.songs";
    songsTab.textContent = t(songsTab.dataset.i18n);
    // Capacity counts stored profiles; choosing may list fewer (same names once).
    const full = statsOf() ? info.stats_v2_full : info.view.singers.length >= 30;
    limitNote.hidden = kind !== "singers" || !full;
    live(limitNote, () => tr(statsOf() ? "capacityStats" : "capacity"));
    const waits = kind === "singers" && stats && !hidden && underway(stats.status);
    waitNote.hidden = !waits || stats.status === "blocked";
    if (waitNote.hidden) waitNote.textContent = "";
    else if (!waitNote.textContent) live(waitNote, () => tr("renameLater"));
    const notes = stats ? [waits && stats.status === "blocked" && stuck, refusal(stats), stats.rename_conflict && ["renameConflict"]].filter(Boolean) : [];
    standingNote.hidden = !notes.length;
    if (standingNote.textContent !== sentences(notes)) live(standingNote, () => sentences(notes));
    byId("user-sync-songs-note").hidden = kind !== "songs" || !rows.length;
    if (!rows.length) content.appendChild(live(document.createElement("p"), hidden || (() => tr("empty")))).className = hidden ? "user-sync-absent" : "";
    const keyOf = item => kind + ":" + (item.stats && item.stats.ref ? item.stats.ref + "\n" + item.display_name
      : kind === "singers" ? item.singer_id || item.display_name : item.event_id || item.media_id || item.source_uid);
    const withdrawn = Boolean(next && next.syncStats && next.syncOrigin && !next.syncRefused && !hidden) && !rows.some(item => keyOf(item) === next.syncKey);
    rows.slice(page * perPage, (page + 1) * perPage).forEach(item => {
      const syncKey = keyOf(item);
      // A refused question would send its old handle again; the new list has another.
      if (held && held.syncKey === syncKey && !(held.syncRefused && held.syncAccess !== item.access)) {
        if (!next) content.appendChild(held);
        next = null;
        if (held.syncOrigin) asked = held;
        return;
      }
      const row = document.createElement("div");
      row.className = "user-sync-row";
      row.syncStats = Boolean(item.stats);
      row.syncKey = syncKey;
      row.syncAccess = item.access;
      row.syncFill = () => { clear(row); row.syncRefused = false; row.classList.remove("is-renaming"); row.syncOrigin = null; fill(row, kind, item); };
      content.insertBefore(row, next);
      fill(row, kind, item);
    });
    if (next) next.remove();
    byId("user-sync-pager").hidden = rows.length <= perPage;
    byId("user-sync-prev").disabled = page === 0;
    byId("user-sync-next").disabled = (page + 1) * perPage >= rows.length;
    applyLocks();
    return withdrawn;
  }
  function open(el, pick) {
    guard(el, async () => {
      const stamp = marker;
      const result = await load();
      if (stamp !== marker || !result.enabled) return;
      // The Host calls the state on this page the present one.
      if (result.generation === state.data.user_sync.generation) stale = "";
      // What this page deleted is told by a reading of its own.
      info = result; outdated = erasing.length > 0; openedBy = el; choosing = pick; page = 0; tab.value = "singers";
      showMemberChoices(); dialog.showModal(); render();
    });
  }
  const checkRow = document.createElement("div");
  checkRow.id = "user-sync-check-row";
  checkRow.hidden = true;
  const check = button("check", checkRow, el => guard(el, async () => { await command("restore"); render(); }));
  check.id = "user-sync-check";
  check.dataset.syncAction = byId("user-sync-restore").dataset.syncAction = "restore";
  byId("user-sync-clear").dataset.syncAction = "clear";
  feedback.after(checkRow);
  const switchTo = (el, enabled) => guard(el, async () => { await command("toggle", {enabled}); await fetchState(); });
  byId("user-sync-toggle").onclick = e => {
    const el = e.currentTarget, enabled = state.data.user_sync.enabled;
    if (!enabled || !unsent()) { switchTo(el, !enabled); return; }
    if (busy) return;
    openConfirm({type:"user-sync-off", anchorElement:el, anchorAlign:"start", focusElement:el, confirmed:() => switchTo(el, false)});
    askTurnOff();
    elements.confirmCancel.focus({preventScroll:true});
  };
  byId("user-sync-restore").onclick = e => guard(e.currentTarget, async () => {
    await command("restore");
    if (info.enabled) { openedBy = byId("user-sync-restore"); choosing = false; page = 0; showMemberChoices(); dialog.showModal(); render(); }
  });
  ["manage","pick","roster"].forEach(key => {
    byId("user-sync-" + key).onclick = e => open(e.currentTarget, key !== "manage");
  });
  byId("user-sync-clear").onclick = () => {
    edit(content, "confirmClear", "clear", () => statsOf() ? erase() : command("clear"));
    if (!statsOf()) return;
    const effect = live(document.createElement("p"), () => sentences([["clearAlso"], ["recordsReturn"]]));
    effect.id = "user-sync-effect";
    effect.className = "user-sync-delete-detail";
    content.firstChild.after(effect);
  };
  byId("user-sync-close").onclick = () => dialog.close();
  const idle = node => () => !node.querySelector("[aria-busy='true']");
  window.BilikaraExportGuard.bindBackdropDismiss(dialog, idle(dialog));
  window.BilikaraExportGuard.bindBackdropDismiss(prompt, idle(prompt), () => byId("remote-names-close").click());
  tab.onchange = () => { page = 0; render(); };
  byId("user-sync-prev").onclick = () => { page--; render(); };
  byId("user-sync-next").onclick = () => { page++; render(); };
  document.addEventListener("bilikara:i18n", sync);
  document.addEventListener("bilikara:i18n", () => {
    [limitNote, waitNote, standingNote, ...content.querySelectorAll("p, span")].forEach(el => { if (el.syncText) el.textContent = el.syncText(); });
    paint(true);
  });
  window.BilikaraUserSync = {sync, followStats, sendWait};
  sync();
})();
