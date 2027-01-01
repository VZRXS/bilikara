// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* A local video on its way through the queue, for Host and Remote alike: the copy
   that the Host prepares, how far it is, why it failed, and a picture that the
   Host's page cannot show. Lists, requests and folders are in local-videos.js. */
(function (root) {
  "use strict";
  // Reasons a song can carry. An unlisted code is worded as a failure without
  // details: what the system said stays out of the page.
  const REASONS = new Set(["local_missing", "source_changed", "writing", "overlap", "unseekable",
    "unsupported_format", "unsupported_codec", "unsupported_layout", "damaged", "no_audio", "decoder", "offline",
    "permission_lost", "not_downloaded", "missing_component", "read_failed", "read_timeout", "write_failed", "space_unknown"]);

  const isLocal = item => item?.media_source?.provider === "local" || Boolean(item?.local_video);
  const available = snapshot => snapshot?.capabilities?.local_videos === 1;

  // A waiting song can become current while its cover is being generated.
  // LAN rows carry no file identity. Neither row ID alone survives every edit.
  function snapshotRow(item, snapshot) {
    if (!item?.id || !item.item_incarnation_id) return null;
    const same = row => row?.id === item.id && row.item_incarnation_id === item.item_incarnation_id;
    return same(snapshot?.current_item) ? snapshot.current_item : snapshot?.playlist?.find(same) || null;
  }

  function reasonText(code, t) {
    const value = String(code || "");
    if (value === "no_space") return t("cache.reason.storage");
    return t(REASONS.has(value) ? `localVideo.reason.${value}` : "localVideo.reason.general");
  }
  // Why the shell did not write a file where the person wanted it.
  const saveRefusal = (code, t) => code === "overlap" ? t("localVideo.saveInSource") : code === "read_failed" ? t("localVideo.saveUnchecked")
    : code === "write_failed" ? t("localVideo.saveFailed") : "";
  const knownReason = code => code === "no_space" || code === "backend_failure" || REASONS.has(code);

  // There is one local split. Keep its last painted percentage across full
  // renders as well as cache-only updates. Always read the latest snapshot
  // when the timer fires: the song, the attempt or LAN access may have gone.
  const preparing = item => item?.cache_status === "downloading" && isLocal(item);
  function preparationDisplay(snapshot, repaint) {
    let key = "", percent = 0, next = 0, timer = null;
    const identity = item => JSON.stringify([snapshot()?.state_epoch, item.item_incarnation_id || item.id]);
    function sync() {
      const data = snapshot();
      const active = preparing(data?.current_item) ? data.current_item : data?.playlist?.find(preparing);
      const id = active ? identity(active) : "";
      const value = Number(active?.cache_progress || 0);
      if (id === key && value === percent) return null;
      const now = performance.now();
      // A new attempt can start at zero before an intermediate queued state
      // reaches the page. A final state or a new song never waits.
      if (id === key && value > percent && now < next) {
        if (!timer) timer = window.setTimeout(() => {
          timer = null;
          refresh();
        }, Math.ceil(next - now));
        return null;
      }
      window.clearTimeout(timer);
      timer = null;
      key = id;
      percent = value;
      next = now + 1000;
      return active;
    }
    function refresh() {
      const active = sync();
      if (active) repaint(active);
    }
    function item(entry) {
      if (!preparing(entry) || entry.cache_progress === percent || key !== identity(entry)) return entry;
      return {...entry, cache_progress: percent};
    }
    return {sync, refresh, item};
  }

  // The Host prepares a copy of the video. A transfer is worded in local-videos.js.
  // One local video is prepared at a time. Until it is done the others wait.
  function behind(item, data) {
    return isLocal(item) && ["pending", "queued"].includes(item.cache_status)
      && [data?.current_item, ...(Array.isArray(data?.playlist) ? data.playlist : [])]
        .some(other => isLocal(other) && other.id !== item.id && other.cache_status === "downloading");
  }
  function cacheText(item, t, data) {
    const status = item?.cache_status;
    const percent = Math.min(99, Math.floor(Number(item?.cache_progress || 0)));
    if (status === "downloading" && percent > 0) return t("localVideo.cache.preparingPercent", {percent});
    if (behind(item, data)) return t("localVideo.cache.behind");
    if (status === "failed") {
      const code = String(item.cache_message || "").trim();
      return knownReason(code) ? reasonText(code, t) : t("localVideo.cache.failed");
    }
    return t({ready: "localVideo.cache.ready", downloading: "localVideo.cache.preparing", queued: "localVideo.cache.queued"}[status] || "localVideo.cache.pending");
  }
  // A refused retry is worded for downloads by the Host.
  const DOWNLOAD_ONLY = ["cache.retryNotDue", "hostError.cacheDone", "hostError.cacheNotRetryable"];
  const retryError = (item, message, t) => isLocal(item) && DOWNLOAD_ONLY.some(key => t(key) === message) ? t("localVideo.cache.notNow") : message;
  // A button that asks for the copy again, in words that hold for its song.
  function retryLabel(button, item, t) {
    const key = isLocal(item) ? "localVideo.cache.retry" : "cache.retryDownload";
    if (button.dataset.i18nTitle !== key) button.dataset.i18nTitle = button.dataset.i18nAriaLabel = key;
    if (button.title === t(key)) return;
    button.title = t(key);
    button.setAttribute("aria-label", t(key));
  }

  // ---- A prepared file this device cannot play ----
  // Nothing is tried again by itself: the person prepares it once more or goes on.
  function rejectedPanel({t, prepare, next}) {
    const panel = document.createElement("div");
    panel.className = "local-playback-rejected hidden";
    panel.setAttribute("role", "status");
    const text = document.createElement("p");
    const actions = document.createElement("div");
    actions.className = "local-playback-rejected-actions";
    for (const [key, look, act] of [["localVideo.cache.retry", "toolbar-button", prepare], ["player.nextSongLabel", "next-button", next]]) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = look;
      button.dataset.i18n = key;
      button.textContent = t(key);
      button.addEventListener("click", event => {
        event.preventDefault();
        // The picture behind the panel plays or pauses on a click.
        event.stopPropagation();
        void act(button);
      });
      // A key that is held down is one press.
      button.addEventListener("keydown", event => {
        if (event.repeat && event.key === "Enter") event.preventDefault();
      });
      actions.append(button);
    }
    panel.append(text, actions);
    return panel;
  }

  function explainRejection(panel, key, t) {
    const text = panel?.querySelector("p");
    if (!text) return;
    text.dataset.i18n = key;
    text.textContent = t(key);
  }

  root.BilikaraLocalVideoPlayback = Object.freeze({
    available, behind, cacheText, explainRejection, isLocal, knownReason, preparationDisplay, reasonText, rejectedPanel, retryError, retryLabel, saveRefusal, snapshotRow,
  });
})(window);
