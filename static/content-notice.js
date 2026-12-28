// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Plain-language reasons for videos the Host cannot request or cache, shared by
// the Host and both Remotes. Rust decides; this file only words its codes and
// checks the official link before anything can open it.
(() => {
  const reasons = {
    content_series: "series", content_course: "paid", content_supporters: "paid",
    content_paid: "paid", content_vip: "paid", content_preview: "preview",
    content_duration_mismatch: "duration", content_no_media: "noMedia",
    content_youtube_restricted: "youtube",
  };
  // The platform marked these itself. Every other reason may be a passing failure.
  const restricted = new Set(["content_series", "content_course", "content_supporters",
    "content_paid", "content_vip", "content_preview"]);
  // Ordinary cache states, not restrictions: the video is missing, or its check
  // is postponed and resumes by itself. They arrive as the whole cache message.
  const plain = {video_unavailable: "unavailable", video_check_deferred: "deferred"};
  const plainKey = value => Object.prototype.hasOwnProperty.call(plain, value) ? plain[value] : "";
  const linkedToastMs = 12000, failureToastMs = 8000;
  let opener = null;

  function officialUrl(value) {
    if (typeof value !== "string" || value.length > 2048 || !/^https:\/\/[^/?#@\\]+\//i.test(value)
      || /[\s\\\u0000-\u001f\u007f]/.test(value)) return "";
    let url;
    try { url = new URL(value); } catch { return ""; }
    if (url.protocol !== "https:" || url.username || url.password || url.port) return "";
    const listed = url.hostname === "www.bilibili.com"
      ? /^\/(?:video|bangumi\/play|cheese)\/[\w/-]*\w\/?$/.test(url.pathname)
      : url.hostname === "www.youtube.com" && url.pathname === "/watch"
        && url.searchParams.getAll("v").length === 1 && /^[\w-]{11}$/.test(url.searchParams.get("v"));
    if (!listed) return "";
    // Only the part or the video ID is needed; tracking and fragments are not.
    const parts = url.searchParams.getAll("p");
    if (url.hostname === "www.youtube.com") return `${url.origin}/watch?v=${url.searchParams.get("v")}`;
    return url.origin + url.pathname + (parts.length === 1 && /^[1-9]\d{0,5}$/.test(parts[0]) ? `?p=${parts[0]}` : "");
  }
  // An older iOS App shows its Remote in a bare WKWebView that drops new windows.
  // The current one adds "bilikaraRemoteMode/1" to its name, so it does not match
  // here, and opens tapped links in the system browser like every other page.
  function canOpenLinks() {
    return Boolean(opener) || !/^Mozilla\/5\.0 \((?:iPhone|iPad|iPod|Macintosh)[^)]*\) AppleWebKit\/[\d.]+ \(KHTML, like Gecko\)(?: Mobile\/\w+)?$/
      .test(globalThis.navigator?.userAgent || "");
  }
  const linkUrl = value => canOpenLinks() ? officialUrl(value) : "";

  // The check itself failing says nothing about the video.
  const isReason = code => typeof code === "string" && /^content_[a-z_]+$/.test(code) && !/^content_check(?:_timeout)?$/.test(code);
  const reasonKey = code => reasons[code] || "other";
  const reasonText = code => isReason(code) ? t(`contentGate.${reasonKey(code)}`) : "";
  const reasonLabel = code => isReason(code) ? t(`contentGate.short.${reasonKey(code)}`) : "";

  // Use only whole provider codes and the status of this attempt. Other
  // download messages still use the shared part selector's translations.
  const waiting = ["pending", "queued"], failed = ["failed"];
  function cacheReason(message, status = "") {
    const text = String(message || "");
    if (!status || status === "failed") {
      if (text === "video_unavailable") return t("contentGate.unavailable");
      if (isReason(text)) return reasonText(text);
    }
    if ((!status || waiting.includes(status)) && text === "video_check_deferred") return t("contentGate.deferred");
    return "";
  }
  // A new failure is announced when it names something the user can act on.
  function announcesFailure(item) {
    return item?.cache_status === "failed" && Boolean(cacheReason(item.cache_message, "failed")
      || String(item.cache_message).includes("下载需要登录 Bilibili")
      || globalThis.BilikaraPartSelector?.extractionMessage?.(item.cache_message));
  }
  // The first song of a snapshot whose failure the earlier one did not have yet.
  // The earlier songs are indexed once, and only when a failure needs them: a
  // long queue may hold many failures, and playback commands wait behind this.
  function newFailure(before, snapshot) {
    let earlier = null;
    for (const item of [snapshot.current_item, ...(snapshot.playlist || [])]) {
      if (!announcesFailure(item)) continue;
      if (!earlier) {
        earlier = new Map();
        // Of entries with the same (or no) identity, the first one counts.
        for (const entry of [before?.current_item, ...(before?.playlist || [])]) {
          const id = entry?.item_incarnation_id;
          if (!earlier.has(id)) earlier.set(id, entry);
        }
      }
      const previous = earlier.get(item.item_incarnation_id);
      if (!previous || previous.cache_status !== "failed" || previous.cache_message !== item.cache_message) return item;
    }
    return null;
  }

  function failure(data) {
    const code = data?.code;
    if (code === "content_check") return {message: t("contentGate.checkStart"), isError: true, url: ""};
    if (code === "content_check_timeout") return {message: t("contentGate.checkTimeout"), isError: false, url: ""};
    if (code === "upload_disabled") return {message: t("catalogUpload.monthlyDisabled"), isError: true, url: ""};
    if (plainKey(code)) return {message: t(`contentGate.${plainKey(code)}`), isError: code === "video_unavailable", url: ""};
    return isReason(code) ? {message: reasonText(code), isError: true, url: linkUrl(data.official_url)} : null;
  }

  // An error carries its own tone and link to whichever toast shows it. Plain
  // text never gains a link, even when it reads the same.
  function toastNotice(message, isError) {
    if (message?.contentNotice) return {...message.contentNotice, stay: failureToastMs};
    return {message: typeof message === "object" ? message?.message || "" : message, isError, url: ""};
  }

  function requestNotice(error, operation) {
    const payload = error?.payload;
    const raw = typeof payload?.error === "string" ? payload.error : "";
    // Older Hosts may only return the exact reason in the error field. The
    // public relay then supplies an HTTP status or generic transport code.
    const code = !payload?.code || /^(?:http_[45]\d\d|internet_remote_request_failed)$/.test(payload.code) ? raw : payload.code;
    const say = message => ({message, isError: true, url: ""});
    // A draw can be repeated but does not identify a single official page.
    if (operation === "draw" && isReason(code)) return say(t("contentGate.drawBlocked", {reason: reasonLabel(code)}));
    const notice = failure({...payload, code});
    if (notice) return notice;
    // Preserve specific upstream advice, including the pool, cache window and
    // missing tools. Unknown provider text must not become a toast or a link.
    const message = typeof localizedApiMessage === "function" ? localizedApiMessage(raw, true) : "";
    if (message) return say(message);
    if (code === "internet_remote_message_too_large") {
      const limits = globalThis.BilikaraInternetTransport;
      return say(payload.completed === true ? t("internetRemote.resultTooLarge", {limit: (limits?.maxMessageBytes || 524288) / 1024})
        : t("internetRemote.messageTooLarge", {limit: (limits?.maxRequestBytes || 16384) / 1024}));
    }
    const own = ["error.requestTimeout", "error.nonJson", "error.invalidJson"].find(key => t(key) === error?.message);
    return say(t(own || (operation === "draw" ? "gatcha.drawFailed" : "error.requestFailed")));
  }
  // Callers keep judging the original error; only its explanation is added.
  async function explain(operation, request) {
    try { return await request; }
    catch (error) {
      if (error && typeof error === "object") error.contentNotice = requestNotice(error, operation);
      throw error;
    }
  }

  function songs(snapshot) {
    return [snapshot?.current_item, ...(snapshot?.playlist || [])].filter(Boolean);
  }
  // Only this request's own song adds the notice to this request's success. A
  // link without a BV number names its song only when it is the one new song.
  function addedMessage(message, before, after, requesterName, url) {
    const known = new Set(songs(before).map(item => item.item_incarnation_id || item.id));
    const added = songs(after).filter(item => !known.has(item.item_incarnation_id || item.id) && item.requester_name === requesterName);
    const link = String(url || ""), video = link.match(/\bBV([0-9A-Za-z]{10})\b/i)?.[1], old = link.match(/\bav([1-9]\d{0,15})\b/i)?.[1];
    const bilibili = (old || /\b(?:b23\.tv|bilibili\.com)\//i.test(link)) && !/\b(?:youtube\.com|youtu\.be)\//i.test(link);
    const own = video ? added.filter(item => item.bvid === `BV${video}`)
      : bilibili && added.length === 1 && added[0].bvid && (!old || !added[0].aid || String(added[0].aid) === old) ? added : [];
    return own.some(item => item.content?.interactive === true) ? `${message} ${t("contentGate.interactive")}` : message;
  }

  function itemCode(item) {
    if (isReason(item?.content?.code)) return item.content.code;
    return item?.cache_status === "failed" && isReason(item.cache_message) ? item.cache_message : "";
  }
  function retryAllowed(item) { return !restricted.has(itemCode(item)); }
  // The one rule for retry controls: at once, only after a stall, or never.
  function retryMode(item) {
    if (!item || !retryAllowed(item)) return "";
    if (item.cache_status === "failed") return "now";
    const tracks = item.cache_download_tracks;
    const checking = Array.isArray(tracks) && tracks.length > 0 && tracks.every(track => ["validating", "ready"].includes(track?.phase));
    return item.cache_status === "downloading" && !checking ? "stalled" : "";
  }
  // A song that can play, or is downloading again, never shows an old reason.
  function itemReason(item) {
    const code = itemCode(item), status = item?.cache_status;
    if (!code || status === "ready" || status === "downloading") return "";
    return status === "failed" || restricted.has(code) ? code : "";
  }
  function plainCode(item) {
    const code = item?.cache_message, status = item?.cache_status;
    const current = code === "video_unavailable" ? failed : code === "video_check_deferred" ? waiting : [];
    return current.includes(status) && !itemReason(item) ? code : "";
  }
  // Restricted songs look unplayable at once, even before the Host stops their
  // cache job. Every badge and state label reads these instead of cache_status.
  const isUnplayable = item => restricted.has(itemReason(item));
  function displayStatus(item) { return isUnplayable(item) ? "failed" : String(item?.cache_status || ""); }
  function stateLabel(item) { return isUnplayable(item) ? t("contentGate.state") : ""; }
  function itemNote(item) {
    const code = itemReason(item);
    if (restricted.has(code)) return t("contentGate.unplayable", {reason: reasonLabel(code)});
    if (code) return reasonText(code);
    if (plainCode(item)) return t(`contentGate.${plainKey(plainCode(item))}`);
    return item?.content?.interactive === true && item.cache_status !== "failed" ? t("contentGate.interactive") : "";
  }
  function itemLabel(item) {
    const key = plainKey(plainCode(item));
    return key ? t(`contentGate.short.${key}`) : reasonLabel(itemReason(item));
  }
  const itemReasonText = item => reasonText(itemReason(item));
  function itemUrl(item) { return itemReason(item) ? linkUrl(item.content?.official_url) : ""; }

  function createLink(url, onEscape) {
    const link = document.createElement("a");
    link.className = "content-notice-link";
    link.href = url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.draggable = false;
    link.textContent = t("contentGate.openOfficial");
    link.addEventListener("click", event => {
      event.stopPropagation();
      if (!opener) return;
      event.preventDefault();
      void opener(url, link);
    });
    if (onEscape) link.addEventListener("keydown", onEscape);
    return link;
  }
  // Rows repaint on every progress tick; an unchanged note keeps its focused link.
  function paintNote(node, text, item) {
    const url = text ? itemUrl(item) : "";
    const visible = Boolean(text) && (Boolean(itemNote(item)) || item?.cache_status === "failed");
    const signature = JSON.stringify([text, url, url && t("contentGate.openOfficial")]);
    if (node.dataset.contentNotice !== signature) {
      node.dataset.contentNotice = signature;
      node.textContent = text;
      if (url) node.append(" ", createLink(url));
    }
    node.classList.toggle("has-content-notice", visible);
  }
  function paintLink(host, item) {
    const url = itemUrl(item), old = host.querySelector(".content-notice-link");
    if (old && old.href === url && old.textContent === t("contentGate.openOfficial")) return;
    old?.remove();
    if (url) host.append(createLink(url));
  }

  // The toast keeps its shared appearance; a linked one stays long enough to use.
  function paintToast(toast, textNode, notice) {
    toast.classList.toggle("has-content-notice", Boolean(notice?.url));
    if (!notice?.url) return notice?.stay || 0;
    let origin = null;
    const link = createLink(notice.url, event => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      toast.classList.add("hidden");
      if (origin?.isConnected) origin.focus({preventScroll: true});
    });
    link.addEventListener("focus", event => { origin = event.relatedTarget; });
    textNode.append(" ", link);
    return linkedToastMs;
  }
  function holdsToast(toast) {
    return toast.classList.contains("has-content-notice") && toast.matches(":hover, :focus-within");
  }
  // A plain toast lets every tap through and leaves after its time. One with a
  // link takes the taps on itself: beside the link, they close it.
  function closeOnTap(toast, close) {
    toast.addEventListener("click", event => {
      if (toast.classList.contains("has-content-notice") && !event.target.closest("a, button")) close();
    });
  }

  // A draw replaces restricted videos by itself, so neither text offers a page.
  function drawMessage(candidate, message) {
    const label = reasonLabel(candidate?.skipped_content_code);
    return [message, label && t("contentGate.drawSkipped", {reason: label})].filter(Boolean).join(" ");
  }

  window.BilikaraContentNotice = Object.freeze({officialUrl, canOpenLinks, failure, requestNotice, explain, toastNotice, addedMessage,
    cacheReason, newFailure, retryAllowed, retryMode, displayStatus, stateLabel, itemNote, itemLabel, itemReasonText, paintNote, paintLink, paintToast, holdsToast, closeOnTap, drawMessage,
    install: options => { opener = options.open; }});
})();
