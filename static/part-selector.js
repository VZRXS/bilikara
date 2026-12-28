// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Shared part-pill presentation and connection-authorized cache requests.
(() => {
  const pending = new Set();
  const paints = new WeakMap();
  let reportedFailure = "";
  // Extraction from a full video (durl) is routine and silent: only blocked or
  // unknown audio sources need a hint, and only failures raise a message.
  function bindingHint(copy, input, source) {
    if (!["unavailable", "unknown"].includes(source)) return;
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
    const reason = globalThis.BilikaraContentNotice?.cacheReason(raw);
    if (reason) return reason;
    const match = String(raw || "").match(/P(\d+) \[(durl_[a-z]+)\]/);
    if (!match) return "";
    const key = "cache." + match[2];
    const message = t(key, { page: match[1] });
    return message === key ? "" : message;
  }
  // Time to notice and read a toast: about seven Chinese or Japanese characters, or eighteen letters, a second.
  function toastTime(message, isError) {
    const text = String(message || ""), wide = (text.match(/[\u3040-\u30ff\u4e00-\u9fff]/g) || []).length;
    return Math.min(12000, Math.max(isError ? 5200 : 3200, 1000 + wide * 145 + (text.length - wide) * 55));
  }
  // The Host words cache states in Chinese and download failures as technical
  // English. Both clients show a plain sentence in the reader's language; the
  // original text stays in diagnostics and the cache log.
  const cacheReasons = [
    // First: a refusal of YouTube is no reason to sign in to Bilibili again.
    [/YouTube media transfer failed|Cannot (?:initialize|read|connect to) YouTube/, "cache.reason.youtube"],
    [/HTTP 401|账号未登录/, "cache.reason.login"],
    [/HTTP 402/, "cache.reason.paid"],
    [/HTTP 403|media access was forbidden/, "cache.refused"],
    [/请求被风控拦截|returned status (?:412|429)/, "cache.reason.limited"],
    [/视频播放地址不可用/, "cache.reason.unavailable"],
    [/returned status (\d+)/, "cache.reason.http", "code"],
    [/HTTP [a-z ]*(?:request|body) failed|all download candidates failed|idle timeout|download deadline exceeded|视频信息读取失败/, "cache.reason.network"],
    [/did not match Content-Length|unexpected Content-|ended before its requested|body was empty/, "cache.reason.incomplete"],
    [/temporary download|preallocate multipart|Cannot stage validated media/, "cache.reason.storage"],
    [/no (?:video|audio) stream is available|found no compatible|neither DASH nor|缓存结果缺少音轨/, "cache.reason.noStream"],
    [/^缓存不可用: (.+?) 下载工具或设置不可用/, "cache.reason.source", "source"],
    [/Host 播放器不支持所需的视频解码/, "cache.reason.decoder"],
    [/媒体下载失败，请查看诊断或重试|Rust 缓存任务失败/, "cache.reason.general"],
    [/^缓存任务已取消$/, "cache.reason.cancelled"],
    [/^已禁用自动缓存$/, "cache.reason.disabled"],
    [/^仅自动缓存前 (\d+) 首，已释放本地缓存$/, "cache.reason.limit", "count"],
    [/^等待当前歌曲重新下载$|^缓存文件已清空，等待重新缓存$/, "cache.reason.again"],
  ];
  // The Host refuses an action in its own words. The dictionary entry with the
  // same Chinese text (spacing and the full stop aside) is the translation; a
  // hostError entry may carry values.
  // Refusals the state core words in English are listed here instead, and so are
  // the ones whose own words do not fit: the request field takes YouTube links too,
  // no client has a field for cookies, and a guest sees no caching window.
  const listedRefusals = {
    "请输入 B 站视频链接": "error.linkNeeded",
    "当前仅支持普通 B 站视频 URL 或 BV/av 号": "error.linkUnsupported",
    "请先登录 Bilibili 或提供 SESSDATA 和 bili_jct": "gatcha.loginOnHost",
    "Invalid YouTube video ID": "request.youtubeInvalid",
    "当前不在自动缓存窗口中": "cache.retryNotDue",
    "user name cannot be empty": "hostError.userNameEmpty",
    "文件选择器未返回可写文档": "remoteExport.locationRefused",
    "session user does not exist": "hostError.userRemoved",
    "session user identity is missing": "hostError.userRemoved",
    "Song is not in this session's played records": "hostError.ratingNotPlayed",
    "playlist item does not exist": "remote.queueItemMissing",
    "playback program changed before Next was applied": "hostError.songChanged",
    "playlist item changed before audio variant selection": "hostError.songChanged",
    "current song changed before volume adjustment": "hostError.songChanged",
    // The client words these itself: with the page's own names for the two sides, and
    // without a cookie field, which neither client has.
    "请先在服务端添加本场 KTV 用户": "session.requireUsers",
    "请登录 Bilibili 账号或输入 Cookie": "gatcha.loginOnHost",
    "曲库更新失败，请稍后重试": "gatcha.refreshFailed",
  };
  function hostMessage(message) {
    const raw = String(message || "").trim(), chinese = state.translations?.languages?.zh || state.translations?.zh;
    if (!raw || !chinese) return "";
    if (Object.prototype.hasOwnProperty.call(listedRefusals, raw)) return t(listedRefusals[raw]);
    const bare = text => String(text).replace(/\s+|。$/g, ""), said = bare(raw);
    // The Host says "check the network" whatever went wrong and adds its own code.
    const details = raw.match(/^无法获取视频信息（(\w+)）/);
    if (details) return t({ network: "error.videoInfoNetwork", invalid_request: "error.videoInfoLink" }[details[1]] || "error.videoInfoFailed");
    // The refusals' own entries come first: a label elsewhere may read the same.
    const refusal = ([key]) => /^(?:host|native)Error\./.test(key), entries = Object.entries(chinese);
    for (const [key, text] of [...entries.filter(refusal), ...entries.filter(entry => !refusal(entry))]) {
      if (bare(text) === said) return t(key);
      if (!refusal([key]) || !text.includes("{")) continue;
      // Spaces differ between the two texts; a quoted system reason keeps its own.
      const names = [], pattern = bare(text).match(/\{\w+\}|[^]/g).map(part => part.length > 1
        ? (names.push(part.slice(1, -1)), "(.+)") : part.replace(/[.*+?^${}()|[\]\\]/, "\\$&")).join("\\s*");
      const match = raw.replace(/。$/, "").match(new RegExp(`^${pattern}$`));
      if (match) return t(key, Object.fromEntries(names.map((name, index) => [name, match[index + 1].trim()])));
    }
    return "";
  }
  // The settings' names for the download sources; the Host reports its own codes.
  const downloadSources = { native: "Rust Native", downkyi: "DownKyi", bbdown: "BBDown" };
  function cacheTrackLabel(label) {
    const gap = state.language === "en" ? " " : "";
    return String(label || "")
      .replace("视频轨", t("cache.videoTrack") + gap).replace("音轨", t("cache.audioTrack") + gap)
      .replace(/（校验中）|\(校验中\)/, ` (${t("status.validating")})`)
      .replace(/（重试(?:中，轨道尝试)? (\d+)\/(\d+)）/, (_, attempt, limit) => ` (${t("cache.retrying", {attempt, limit})})`).trim();
  }
  function cacheMessage(message, status = "") {
    const raw = String(message || "").trim().split("\n")[0].trim();
    if (!raw) return "";
    const reason = globalThis.BilikaraContentNotice?.cacheReason(message, status);
    if (reason) return reason;
    if (/^(?:video_|content_)/.test(raw)) {
      if (status === "failed") return t("cache.reason.general");
      if (status === "downloading") return t("cache.caching");
      return status === "pending" || status === "queued" ? t("status.pendingCache") : "";
    }
    const extraction = extractionMessage(raw);
    if (extraction) return extraction;
    const login = raw.match(/(BBDown|DownKyi\/aria2c) 下载需要登录 Bilibili/);
    if (login) return t("cache.downloadLoginRequired", {source: login[1]});
    if (raw === "已缓存" || raw === "缓存已完成" || raw.includes("缓存完成")) return t("cache.ready");
    if (/^等待(?: Rust )?缓存(?:队列)?$/.test(raw) || raw.includes("等待优先缓存")) return t("status.pendingCache");
    if (raw === "正在校验缓存") return t("status.checking");
    const progress = raw.match(/^缓存中\s*([0-9.]+)%$/);
    if (progress) return `${t("status.caching")} ${progress[1]}%`;
    for (const [pattern, key, value] of cacheReasons) {
      const match = raw.match(pattern);
      if (match) return t(key, value ? {[value]: (value === "source" && downloadSources[match[1]]) || match[1]} : {});
    }
    if (/^缓存失败:?$/.test(raw)) return t("cache.failed");
    // An unlisted reason stays in the diagnostics.
    if (raw.startsWith("缓存失败:")) return t("cache.reason.general");
    if (raw.includes("开始缓存视频") || raw.includes("正在缓存")) return t("cache.caching");
    const line = raw.match(/^(.+ · )?(.+?)：(.+?) \/ (.+)$/);
    if (line) return `${line[1] || ""}${line[2] === "总计" ? t("cache.total") : cacheTrackLabel(line[2])}${t("cache.colon")}${line[3]} / ${line[4] === "估算中" ? t("cache.estimating") : line[4]}`;
    return status === "failed" ? t("cache.reason.general") : cacheTrackLabel(raw);
  }
  function trackRestriction(mode) {
    if (mode === "switching") return "cast.trackSwitching";
    return ["pending", "file_required"].includes(mode) ? `cast.error.cast_track_${mode}` : "";
  }
  function renderCastStatus(output, hasChoices) {
    const message = document.getElementById("audio-variant-cast-status");
    if (!message) return;
    const mode = output?.target === "cast" && output.audio_track_switch;
    const error = ["cast_track_prepare_failed", "cast_track_rejected", "cast_track_no_delivery", "cast_track_restore_failed"].includes(output?.last_error)
      ? output.last_error : "";
    // That another operation runs is what the disabled buttons say already. A
    // line is for what the reader has to do something about.
    const key = error ? `cast.error.${error}` : mode === "file_required" ? trackRestriction(mode) : "";
    const text = hasChoices && key ? t(key) : "";
    message.hidden = !text;
    if (message.textContent !== text) message.textContent = text;
  }
  function selectionError(error) {
    const key = error.code === "cast_command_unsupported" ? "cast.error.trackSwitchUnsupported" : `cast.error.${error.code}`;
    const message = t(key);
    return message !== key ? message : error;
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
    const failureMessage = failed ? cacheMessage(task.message, "failed") || t("cache.failed") : "";
    const failureKey = failed ? `${item.item_incarnation_id}:${task.cache_attempt_token}:${task.page}:${failureMessage}` : "";
    if (failureKey !== reportedFailure) {
      reportedFailure = failureKey;
      // Its own notice keeps it on screen as long as a rejected request's.
      if (failureKey) reportError?.({contentNotice: {message: failureMessage, isError: true, url: ""}});
    }
    const requestKey = `${item?.item_incarnation_id}:`;
    const taskBusy = supplementInFlight(task);
    const busy = taskBusy || requestInFlight(item);
    const output = snapshot?.media_output;
    const castTrack = output?.target === "cast" ? output.audio_track_switch : null;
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
      const request = post("/api/cache/audio", {item_id: item.id, expected_item_incarnation_id: item.item_incarnation_id, page});
      await (globalThis.BilikaraContentNotice?.explain("audio", request) ?? request);
    } catch (error) {
      reportError(error);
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
  window.BilikaraPartSelector = Object.freeze({ bindingHint, extractionMessage, toastTime, hostMessage, cacheMessage, cacheTrackLabel, syncLabels, supplementVariants, paintProgress, cacheAudio, renderCastStatus, selectionError });
})();
