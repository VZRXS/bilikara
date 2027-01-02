// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function initializeSongDetail(global) {
  "use strict";
  let nextDetailId = 0;

  // Covers and avatars come from outside the Host and can fail at any time. The
  // node stays, so a later load of the same image shows it again.
  const ARTWORK = ".song-detail-cover img, .song-cover img, .queue-current-cover img, .follow-up-avatar, .follow-browser-avatar";
  for (const type of ["error", "load"]) {
    global.document?.addEventListener?.(type, (event) => {
      if (event.target?.matches?.(ARTWORK)) event.target.toggleAttribute("data-artwork-failed", type === "error");
    }, true);
  }

  function stringValue(value) {
    return String(value ?? "").trim();
  }

  function firstValue(item, keys) {
    for (const key of keys) {
      const value = stringValue(item?.[key]);
      if (value) {
        return value;
      }
    }
    return "";
  }

  function normalizeBvidValue(value) {
    const candidate = stringValue(value);
    return /^bv[0-9a-z]+$/i.test(candidate) ? `BV${candidate.slice(2)}` : "";
  }

  function bvidFromBilibiliUrl(value) {
    const candidate = stringValue(value);
    if (!candidate) {
      return "";
    }
    try {
      const parsed = new URL(candidate);
      const hostname = parsed.hostname.toLowerCase();
      if (hostname !== "bilibili.com" && !hostname.endsWith(".bilibili.com")) {
        return "";
      }
      const match = parsed.pathname.match(/^\/video\/(bv[0-9a-z]+)(?:\/|$)/i);
      return normalizeBvidValue(match?.[1]);
    } catch {
      return "";
    }
  }

  function normalizedBvid(item) {
    const direct = stringValue(item?.bvid);
    if (direct) {
      return normalizeBvidValue(direct);
    }
    for (const key of ["url", "resolved_url", "original_url"]) {
      const recovered = bvidFromBilibiliUrl(item?.[key]);
      if (recovered) {
        return recovered;
      }
    }
    return "";
  }

  function canonicalBilibiliUrl(item) {
    const bvid = normalizedBvid(item);
    if (!/^BV[0-9a-z]{10}$/i.test(bvid)) return "";
    let page = item?.page;
    if (page == null) {
      for (const key of ['resolved_url', 'original_url', 'url']) {
        try {
          const url = new URL(stringValue(item?.[key]));
          if (bvidFromBilibiliUrl(url.href) === bvid && url.searchParams.getAll('p').length === 1) {
            page = url.searchParams.get('p'); break;
          }
        } catch {}
      }
    }
    const validPage = (typeof page === 'number' || typeof page === 'string')
      && /^[1-9]\d{0,9}$/.test(String(page)) && Number.isSafeInteger(Number(page)) && Number(page) <= 2147483647;
    return `https://www.bilibili.com/video/${bvid}${validPage ? `?p=${Number(page)}` : ''}`;
  }

  function renderBilibiliMetadata(elements, item, translate) {
    const bvid = normalizedBvid(item);
    const bilibiliUrl = canonicalBilibiliUrl(item);
    elements.bvid.textContent = bvid;
    elements.bvid.classList.toggle("hidden", !bvid);
    elements.bilibiliLink.textContent = bilibiliUrl ? translate("search.openOnBilibili") : "";
    elements.bilibiliLink.classList.toggle("hidden", !bilibiliUrl);
    if (bilibiliUrl) {
      elements.bilibiliLink.href = bilibiliUrl;
      elements.bilibiliLink.removeAttribute("aria-disabled");
      elements.bilibiliLink.removeAttribute("tabindex");
    } else {
      elements.bilibiliLink.removeAttribute("href");
      elements.bilibiliLink.setAttribute("aria-disabled", "true");
      elements.bilibiliLink.setAttribute("tabindex", "-1");
    }
    return bilibiliUrl;
  }

  function normalizeBilibiliImageUrl(value) {
    const url = stringValue(value);
    if (url.startsWith("//")) {
      return `https:${url}`;
    }
    return /^http:\/\/(?:[^./]+\.)*hdslb\.com(?=[:/]|$)/i.test(url)
      ? `https://${url.slice("http://".length)}`
      : url;
  }

  function normalizedCoverUrl(item) {
    return normalizeBilibiliImageUrl(
      firstValue(item, ["cover_url", "cover", "pic", "pic_url", "thumbnail"]),
    );
  }

  function normalizedAvatarUrl(item) {
    return normalizeBilibiliImageUrl(
      firstValue(item, ["owner_avatar_url", "owner_avatar", "avatar_url", "face"]),
    );
  }

  function renderOwnerLabel(container, item, name, owners = [], translate = global.t) {
    container.classList.add("song-detail-owner");
    const avatarUrl = ownerAvatarFromCachedOwners(item, owners);
    const mark = document.createElement(avatarUrl ? "img" : "span");
    if (avatarUrl) {
      mark.className = "song-detail-owner-avatar";
      mark.alt = "";
      mark.referrerPolicy = "no-referrer";
      mark.src = avatarUrl;
    } else {
      mark.className = "song-detail-up-mark owner-badge";
      mark.textContent = translate?.("owner.badge") || "UP";
      mark.title = translate?.("owner.badgeLabel") || mark.textContent;
    }
    const label = document.createElement("strong");
    label.textContent = name;
    container.replaceChildren(mark, label);
  }

  function ownerAvatarFromCachedOwners(item, owners) {
    const directAvatar = normalizedAvatarUrl(item);
    if (directAvatar) {
      return directAvatar;
    }
    const candidates = Array.isArray(owners) ? owners : [];
    const ownerName = firstValue(item, ["owner_name", "author"]).toLowerCase();
    const ownerMid = firstValue(item, ["owner_mid", "mid"]);
    const nameMatch = ownerName
      ? candidates.find((owner) => firstValue(owner, ["name", "owner_name"]).toLowerCase() === ownerName)
      : null;
    const uidMatch = candidates.find((owner) => firstValue(owner, ["uid", "mid"]) === ownerMid);
    const uidMatchName = firstValue(uidMatch, ["name", "owner_name"]).toLowerCase();
    const matchedOwner = nameMatch || (uidMatch && (!ownerName || uidMatchName === ownerName) ? uidMatch : null);
    return normalizedAvatarUrl(matchedOwner);
  }

  function formatDuration(value) {
    const raw = stringValue(value);
    if (!raw) {
      return "";
    }
    if (raw.includes(":")) {
      return raw;
    }
    const seconds = Number(raw);
    if (!Number.isFinite(seconds) || seconds < 0) {
      return raw;
    }
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor((seconds % 3600) / 60);
    const remainder = String(Math.floor(seconds % 60)).padStart(2, "0");
    return hours > 0
      ? `${hours}:${String(minutes).padStart(2, "0")}:${remainder}`
      : `${minutes}:${remainder}`;
  }

  // Play counts on the cards and in the detail follow the interface language: 1.2亿, 1.2億 or 120M.
  function formatPlayCount(value, language = document.documentElement.lang) {
    const raw = stringValue(value);
    const numeric = Number(raw.replace(/,/g, ""));
    if (!raw || !Number.isFinite(numeric)) {
      return raw;
    }
    const units = /^en/i.test(language)
      ? [[1e9, "B"], [1e6, "M"], [1e4, "k", 1e3]]
      : [[1e8, /^ja/i.test(language) ? "億" : "亿"], [1e4, "万"]];
    const unit = units.find(([from]) => numeric >= from);
    if (!unit) {
      return String(Math.round(numeric));
    }
    const scaled = numeric / (unit[2] || unit[0]);
    return `${Number(scaled.toFixed(scaled >= 10 ? 0 : 1))}${unit[1]}`;
  }

  function ratingValue(item) {
    const raw = firstValue(item, ["rank", "rating", "score"]);
    const numeric = Number(raw.replace(",", "."));
    if (!Number.isFinite(numeric) || numeric <= 0) {
      return null;
    }
    return Math.max(0, Math.min(5, numeric));
  }

  function createSongDetailController(options) {
    const container = options?.container;
    const translate = typeof options?.t === "function" ? options.t : (key) => key;
    const requestLink = typeof options?.onRequest === "function" ? options.onRequest : async () => false;
    const onOpenExternal = typeof options?.onOpenExternal === "function" ? options.onOpenExternal : null;
    const resolveReturnFocus = typeof options?.resolveReturnFocus === "function"
      ? options.resolveReturnFocus
      : null;
    const onClose = typeof options?.onClose === "function" ? options.onClose : null;
    // Optional shared modal key dispatcher (Remote): { id, register, opened, closed }.
    const modal = options?.modal || null;
    const requestButtonClass = stringValue(options?.requestButtonClass);
    const nextButtonClass = stringValue(options?.nextButtonClass);
    if (!container) {
      return null;
    }

    const root = document.createElement("section");
    root.className = "song-detail-view hidden";
    root.setAttribute("aria-hidden", "true");
    root.setAttribute("role", "dialog");
    const titleId = `song-detail-title-${++nextDetailId}`;
    root.setAttribute("aria-labelledby", titleId);
    root.innerHTML = `
      <div class="song-detail-backdrop"></div>
      <div class="song-detail-surface">
        <article class="song-detail-card" role="document">
          <button type="button" class="song-detail-close" data-song-detail-close aria-label="${translate("common.close")}"><svg class="close-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="m6 6 12 12M18 6 6 18" /></svg></button>
          <h3 class="song-detail-title" data-song-detail-title></h3>
          <div class="song-detail-hero">
            <div class="song-detail-cover" data-song-detail-cover>
              <span class="song-detail-cover-fallback">Bili</span>
              <span class="song-detail-duration hidden" data-song-detail-duration></span>
            </div>
            <div class="song-detail-facts">
              <div class="song-detail-owner" data-song-detail-owner></div>
              <div class="song-detail-bvid hidden" data-song-detail-bvid></div>
              <a class="song-detail-bilibili-link hidden" data-song-detail-bilibili-link target="_blank" rel="noopener noreferrer"></a>
              <div class="song-detail-metrics">
                <div class="song-detail-metric">
                  <span data-song-detail-plays-label></span>
                  <strong data-song-detail-plays>—</strong>
                </div>
                <div class="song-detail-metric">
                  <span data-song-detail-rating-label></span>
                  <strong data-song-detail-rating>—</strong>
                </div>
              </div>
            </div>
          </div>
          <div class="song-detail-actions">
            <button type="button" class="song-detail-request ui-icon ui-icon-queue" data-song-detail-request>${translate("request.submit")}</button>
            <button type="button" class="song-detail-next ui-icon ui-icon-next" data-song-detail-next>${translate("request.moveNext")}</button>
          </div>
        </article>
      </div>`;
    container.appendChild(root);

    const elements = {
      close: root.querySelector("[data-song-detail-close]"),
      cover: root.querySelector("[data-song-detail-cover]"),
      duration: root.querySelector("[data-song-detail-duration]"),
      owner: root.querySelector("[data-song-detail-owner]"),
      bvid: root.querySelector("[data-song-detail-bvid]"),
      bilibiliLink: root.querySelector("[data-song-detail-bilibili-link]"),
      playsLabel: root.querySelector("[data-song-detail-plays-label]"),
      plays: root.querySelector("[data-song-detail-plays]"),
      ratingLabel: root.querySelector("[data-song-detail-rating-label]"),
      rating: root.querySelector("[data-song-detail-rating]"),
      title: root.querySelector("[data-song-detail-title]"),
      request: root.querySelector("[data-song-detail-request]"),
      next: root.querySelector("[data-song-detail-next]"),
    };
    requestButtonClass.split(/\s+/).filter(Boolean).forEach((className) => elements.request.classList.add(className));
    nextButtonClass.split(/\s+/).filter(Boolean).forEach((className) => elements.next.classList.add(className));

    elements.title.id = titleId;
    elements.close.dataset.i18nAriaLabel = "common.close";
    elements.playsLabel.dataset.i18n = "search.playCountLabel";
    elements.ratingLabel.dataset.i18n = "search.detailRating";
    elements.bilibiliLink.dataset.i18n = "search.openOnBilibili";
    let activeItem = null, localVideo = null;
    const onRequest = (url, position, item) => localVideo
      ? global.BilikaraLocalVideos.current.request(localVideo, position)
      : requestLink(url, position, item);
    let activeUrl = "";
    let activeBilibiliUrl = "";
    let generation = 0;
    let closeTimer = 0;
    let previouslyFocused = null;

    function setBusy(busy, activeButton = null) {
      [elements.request, elements.next].forEach((button) => {
        button.disabled = busy || !activeUrl;
        if (busy && button === activeButton) {
          button.setAttribute("aria-busy", "true");
        } else {
          button.removeAttribute("aria-busy");
        }
      });
      elements.request.dataset.i18n = "request.submit";
      elements.next.dataset.i18n = "request.moveNext";
      elements.request.textContent = translate("request.submit");
      elements.next.textContent = translate("request.moveNext");
      if (busy && activeButton) {
        activeButton.dataset.i18n = "search.adding";
        activeButton.textContent = translate("search.adding");
      }
    }

    function render(item) {
      if (localVideo) {
        const hero = root.querySelector(".song-detail-hero");
        hero.classList.add("hidden");
        const facts = document.createElement("div");
        facts.className = "local-video-facts";
        hero.after(facts);
        global.BilikaraLocalVideos.current.facts(facts, localVideo);
        elements.title.textContent = localVideo.song || item.title;
        elements.close.setAttribute("aria-label", translate("common.close"));
        setBusy(false);
        return;
      }
      elements.close.setAttribute("aria-label", translate("common.close"));
      elements.playsLabel.textContent = translate("search.playCountLabel");
      elements.ratingLabel.textContent = translate("search.detailRating");
      const coverUrl = normalizedCoverUrl(item);
      elements.cover.querySelector("img")?.remove();
      elements.cover.classList.toggle("is-empty", !coverUrl);
      if (coverUrl) {
        const image = document.createElement("img");
        image.alt = "";
        image.referrerPolicy = "no-referrer";
        image.src = coverUrl;
        image.decoding = "async";
        elements.cover.prepend(image);
      }

      const duration = formatDuration(firstValue(item, ["duration", "preserved_1", "length"]));
      elements.duration.textContent = duration;
      elements.duration.classList.toggle("hidden", !duration);
      elements.title.textContent = stringValue(item?.title) || stringValue(item?.bvid) || "Bilibili";
      renderOwnerLabel(elements.owner, item, firstValue(item, ["owner_name", "author"]) || translate("search.detailOwnerUnknown"), [], translate);
      activeBilibiliUrl = renderBilibiliMetadata(elements, item, translate);
      elements.plays.textContent = formatPlayCount(firstValue(item, ["played_count", "play_count", "play", "view", "views"])) || "—";
      const rating = ratingValue(item);
      elements.rating.textContent = rating == null ? "—" : `${Number(rating.toFixed(1))} / 5`;
      setBusy(false);
    }

    function clearLocal() {
      if (!localVideo) return;
      root.querySelector(".local-video-facts")?.remove();
      root.querySelector(".song-detail-hero").classList.remove("hidden");
      localVideo = null;
    }

    function show(item, video) {
      const itemUrl = video || firstValue(item, ["url", "resolved_url", "original_url"]);
      if (!itemUrl) {
        return false;
      }
      const destination = options.resolveContainer?.() || container;
      if (root.parentElement !== destination) destination.appendChild(root);
      root.classList.toggle("is-page-modal", destination === document.body);
      root.setAttribute("aria-modal", String(destination === document.body || document.documentElement?.dataset?.uiClient === "remote"));
      generation += 1;
      clearLocal();
      localVideo = video;
      activeItem = { ...(item || {}) };
      activeUrl = itemUrl;
      previouslyFocused = document.activeElement;
      global.clearTimeout(closeTimer);
      root.classList.remove("hidden", "closing");
      root.setAttribute("aria-hidden", "false");
      render(activeItem);
      modal?.opened(modal.id);
      global.requestAnimationFrame(() => elements.close?.focus({ preventScroll: true }));
      return true;
    }

    function close({ immediate = false, restoreFocus = true, reason = "dismiss" } = {}) {
      if (root.classList.contains("hidden")) {
        return;
      }
      generation += 1;
      const closeGeneration = generation;
      const closingItem = activeItem;
      const closingFocus = previouslyFocused;
      const finish = () => {
        if (closeGeneration !== generation) {
          return;
        }
        root.classList.add("hidden");
        root.classList.remove("closing");
        root.setAttribute("aria-hidden", "true");
        activeItem = null;
        clearLocal();
        activeUrl = "";
        activeBilibiliUrl = "";
        renderBilibiliMetadata(elements, null, translate);
        if (restoreFocus) {
          const focusTarget = closingFocus?.isConnected
            ? closingFocus
            : resolveReturnFocus?.(closingFocus, closingItem);
          if (focusTarget?.isConnected && typeof focusTarget.focus === "function") {
            focusTarget.focus({ preventScroll: true });
          }
        }
        previouslyFocused = null;
        // After the focus restore above, so a layer still open on top keeps focus.
        modal?.closed(modal.id);
        onClose?.({ item: closingItem, reason, restoredFocus: restoreFocus });
      };
      if (immediate) {
        finish();
        return;
      }
      root.classList.add("closing");
      closeTimer = global.setTimeout(finish, 220);
    }

    async function request(position) {
      if (!activeUrl || elements.request.disabled || elements.next.disabled) {
        return;
      }
      const activeButton = position === "next" ? elements.next : elements.request;
      const requestGeneration = generation;
      setBusy(true, activeButton);
      try {
        const completed = await onRequest(activeUrl, position, activeItem);
        if (completed === true && requestGeneration === generation) {
          close();
        }
      } finally {
        if (requestGeneration === generation && !root.classList.contains("hidden")) {
          setBusy(false);
        }
      }
    }

    elements.close.addEventListener("click", () => close());
    root.addEventListener("click", (event) => {
      if (!event.target.closest(".song-detail-card")) {
        close();
      }
    });
    elements.bilibiliLink.addEventListener("click", (event) => {
      if (!activeBilibiliUrl) {
        event.preventDefault();
        return;
      }
      if (onOpenExternal) {
        event.preventDefault();
        onOpenExternal(activeBilibiliUrl, elements.bilibiliLink);
      }
    });
    elements.request.addEventListener("click", () => request("tail"));
    elements.next.addEventListener("click", () => request("next"));
    // With a dispatcher, the detail is a layer until its 220 ms exit ends
    // (closing); the dispatcher then owns Tab and Escape before this listener.
    modal?.register(modal.id, {
      rank: 9.5,
      isOpen: () => !root.classList.contains("hidden") && root.getAttribute("aria-modal") === "true",
      closing: () => root.classList.contains("closing"),
      root: () => root, initialFocus: () => elements.close,
      escape: () => close(),
    });
    root.addEventListener("keydown", (event) => {
      if (event.key === "Tab" && root.getAttribute("aria-modal") === "true") {
        const nodes = [...root.querySelectorAll('button,a[href],input,select,textarea,[tabindex]')]
          .filter(node => !node.disabled && node.tabIndex >= 0 && node.getClientRects().length);
        const first = nodes[0], last = nodes[nodes.length - 1];
        if (event.shiftKey && document.activeElement === first) {event.preventDefault();last?.focus();}
        else if (!event.shiftKey && document.activeElement === last) {event.preventDefault();first?.focus();}
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        close();
      }
    });

    return {
      open: item => show(item, null),
      openLocal: video => show({title:video.title}, video),
      get localItem() { return localVideo; },
      localizeVideo() {
        if (localVideo) global.BilikaraLocalVideos.current.facts(root.querySelector(".local-video-facts"), localVideo);
      },
      close,
      isOpen: () => !root.classList.contains("hidden"),
      // An answered request closes the song it was sent from, never the next one.
      closeFor: (url) => { if (activeUrl === url) close({ immediate: true }); },
      root,
    };
  }

  global.BilikaraSongDetail = {
    canonicalBilibiliUrl,
    createSongDetailController,
    formatPlayCount,
    normalizeBilibiliImageUrl,
    normalizedBvid,
    ownerAvatarFromCachedOwners,
    renderOwnerLabel,
  };
})(window);
