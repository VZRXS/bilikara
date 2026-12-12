// Shared part-pill presentation and connection-authorized cache requests.
(() => {
  const pending = new Set();
  const paints = new WeakMap();
  let reportedFailure = "";
  let reportedExtraction = "";
  function bindingHint(copy, input, source) {
    if (!["durl", "unavailable", "unknown"].includes(source)) return;
    const hint = document.createElement("div");
    hint.className = "part-audio-hint";
    hint.dataset.i18n = "binding." + source;
    hint.textContent = t(hint.dataset.i18n);
    if (source === "unknown") {
      hint.hidden = !input.checked;
      input.addEventListener("change", () => { hint.hidden = !input.checked; });
    }
    copy.append(hint);
  }
  function extractionMessage(raw) {
    const match = String(raw || "").match(/P(\d+) \[(durl_[a-z]+)\]/);
    if (!match) return "";
    const key = "cache." + match[2];
    const message = t(key, { page: match[1] });
    return message === key ? "" : message;
  }
  function notifyExtraction(snapshot, previous, show) {
    for (const item of [snapshot.current_item, ...(snapshot.playlist || [])]) {
      if (!item || item.cache_status !== "downloading") continue;
      for (const track of item.cache_download_tracks || []) {
        const page = track.audio_extraction_page;
        if (!page) continue;
        const before = [previous?.current_item, ...(previous?.playlist || [])]
          .find(entry => entry?.item_incarnation_id === item.item_incarnation_id);
        if (!before?.cache_download_tracks?.some(old => old.audio_extraction_page === page)) {
          show(t("cache.durl_extract", { page }));
        }
      }
    }
  }
  function trackRestriction(mode) {
    if (mode === "switching") return "cast.trackSwitching";
    return ["pending", "file_required"].includes(mode) ? `cast.error.cast_track_${mode}` : "";
  }
  function renderCastStatus(output, hasChoices) {
    const message = document.getElementById("audio-variant-cast-status");
    if (!message) return;
    const mode = output?.target === "purek" && output.audio_track_switch;
    const error = ["cast_track_prepare_failed", "cast_track_rejected", "cast_track_no_delivery", "cast_track_restore_failed"].includes(output?.last_error)
      ? output.last_error : "";
    const key = error ? `cast.error.${error}` : trackRestriction(mode);
    const text = hasChoices && key ? t(key) : "";
    message.hidden = !text;
    if (message.textContent !== text) message.textContent = text;
  }
  function selectionError(error) {
    const key = error.code === "cast_command_unsupported" ? "cast.error.trackSwitchUnsupported" : `cast.error.${error.code}`;
    const message = t(key);
    return message !== key ? message : error.message;
  }
  function supplement(snapshot, item) {
    const value = snapshot?.audio_supplements?.[item?.id];
    return value?.item_incarnation_id === item?.item_incarnation_id ? value : null;
  }
  function requestInFlight(item) {
    const prefix = `${item?.item_incarnation_id}:`;
    return [...pending].some(key => key.startsWith(prefix));
  }
  function supplementInFlight(task) {
    return task?.status === "queued" || task?.status === "downloading";
  }
  function supplementVariants(snapshot, item) {
    return supplement(snapshot, item)?.ready?.audio_variants || [];
  }
  function paintProgress(roots, snapshot, item, locked = false, reportError) {
    const task = supplement(snapshot, item);
    const failed = task?.status === "failed" && ![...(item?.audio_variants || []), ...supplementVariants(snapshot, item)]
      .some(variant => Number(variant.page) === task.page);
    const extracting = supplementInFlight(task) && extractionMessage(task.message);
    const extractionKey = extracting ? item.item_incarnation_id + ":" + task.cache_attempt_token : "";
    if (reportedExtraction !== extractionKey) {
      reportedExtraction = extractionKey;
      if (extracting) reportError?.(extracting, false);
    }
    const failureMessage = failed ? extractionMessage(task.message) || String(task.message || "").trim() || t("cache.failed") : "";
    const failureKey = failed ? `${item.item_incarnation_id}:${task.cache_attempt_token}:${task.page}:${failureMessage}` : "";
    if (failureKey !== reportedFailure) {
      reportedFailure = failureKey;
      if (failureKey) reportError?.(failureMessage);
    }
    const requestKey = `${item?.item_incarnation_id}:`;
    const taskBusy = supplementInFlight(task);
    const busy = taskBusy || requestInFlight(item);
    const output = snapshot?.media_output;
    const castTrack = output?.target === "purek" ? output.audio_track_switch : null;
    const cachedVariants = castTrack === "remux" ? new Set([...(item?.audio_variants || []), ...supplementVariants(snapshot, item)]
      .filter(variant => variant.audio_url).map(variant => variant.id)) : null;
    for (const root of roots) for (const button of root?.querySelectorAll(".audio-variant-button") || []) {
      if (button.dataset.itemId !== item?.id) continue;
      const bound = button.dataset.bound === "true";
      const active = !bound && (pending.has(requestKey + button.dataset.page)
        || (taskBusy && Number(button.dataset.page) === task.page));
      const restriction = bound && (trackRestriction(castTrack)
        || (cachedVariants && !cachedVariants.has(button.dataset.variantId) ? "cast.error.cast_track_not_cached" : ""));
      button.disabled = bound ? locked || Boolean(restriction) : busy || item?.cache_status !== "ready";
      if (active) button.setAttribute("aria-busy", "true");
      else button.removeAttribute("aria-busy");
      const pageFailed = !active && failed && Number(button.dataset.page) === task.page;
      button.dataset.audioCache = active ? "pending" : pageFailed ? "failed" : "";
      const label = button.querySelector(".audio-variant-button-text")?.textContent || "";
      let description = pageFailed ? failureMessage : "";
      if (bound) {
        if (restriction) description = t(restriction);
        else if (cachedVariants) description = t("cast.trackRemux");
      } else if (active) {
        description = extracting || t(taskBusy && Number(button.dataset.page) === task.page
          ? (task.status === "queued" ? "player.partCacheQueued" : "player.partCacheDownloading")
          : "player.partCacheRequested");
      } else if (item?.cache_status !== "ready") {
        description = t("player.partCacheNeedsCurrent");
      } else if (busy) {
        description = t("player.partCacheAnother");
      }
      button.title = description ? `${label}: ${description}` : label;
      if (description) button.setAttribute("aria-description", description);
      else button.removeAttribute("aria-description");
      let progress = button.querySelector(".audio-part-progress");
      if (!progress) {
        progress = document.createElement("span");
        progress.className = "audio-part-progress";
        progress.setAttribute("aria-hidden", "true");
        button.prepend(progress);
      }
      const old = paints.get(button);
      const draw = () => {
        if (!button.isConnected) return;
        const percent = task?.progress;
        button.classList.toggle("is-cache-indeterminate", active && percent == null);
        button.style.setProperty("--audio-cache-progress", `${Number.isFinite(percent) ? Math.max(0, Math.min(100, percent)) : 0}%`);
        paints.set(button, {at: performance.now(), timer: 0});
      };
      if (old?.timer) clearTimeout(old.timer);
      if (active && old && performance.now() - old.at < 1000) {
        paints.set(button, {...old, timer: setTimeout(draw, 1000 - (performance.now() - old.at))});
      } else draw();
    }
  }
  async function cacheAudio({item, page, snapshot, post, refresh, reportError}) {
    const key = `${item.item_incarnation_id}:${page}`;
    const task = supplement(snapshot, item);
    if (!Number.isSafeInteger(page) || page < 1 || item.cache_status !== "ready"
      || requestInFlight(item) || supplementInFlight(task)) return;
    pending.add(key);
    refresh();
    try {
      await post("/api/cache/audio", {item_id: item.id, expected_item_incarnation_id: item.item_incarnation_id, page});
    } catch (error) {
      reportError(error.message);
    } finally {
      pending.delete(key);
      refresh();
    }
  }
  function syncLabels(root) {
    root?.querySelectorAll(".audio-variant-button-label").forEach(label => {
      const text = label.querySelector(".audio-variant-button-text");
      if (!text || !label.clientWidth) return;
      const distance = Math.max(0, text.scrollWidth - label.clientWidth);
      label.classList.toggle("is-overflowing", distance > 1);
      label.style.setProperty("--part-scroll-distance", `${distance}px`);
      label.style.setProperty("--part-scroll-duration", `${Math.max(6, distance / 30 + 3)}s`);
    });
  }
  window.BilikaraPartSelector = Object.freeze({ bindingHint, extractionMessage, notifyExtraction, syncLabels, supplementVariants, paintProgress, cacheAudio, renderCastStatus, selectionError });
})();
