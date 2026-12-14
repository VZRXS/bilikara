(function initPresentationRenderer(globalScope, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) {
    module.exports = api;
  }
  globalScope.BilikaraPresentationRenderer = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function createPresentationRenderer() {
  "use strict";

  const svgNamespace = "http://www.w3.org/2000/svg";

  // Element-level iOS policy only. Leave split audio/system audio routes and
  // WKWebView-wide AirPlay configuration alone. The control flag is a bounded
  // diagnostic A/B input applied before assigning a source, never during play.
  function keepVideoLocal(video, platform, control = false) {
    if (platform !== "ios" || video.currentSrc || video.hasAttribute?.("src")) return false;
    video.dataset.remoteVideoPolicy = control ? "control" : "deny";
    if (control) return false;
    video.disableRemotePlayback = true;
    video.setAttribute("disableRemotePlayback", "");
    video.setAttribute("x-webkit-airplay", "deny");
    return true;
  }

  function createElement(tagName, className = "") {
    const node = document.createElement(tagName);
    if (className) {
      node.className = className;
    }
    return node;
  }

  function createDataElement(tagName, className, dataName) {
    const node = createElement(tagName, className);
    node.setAttribute(`data-${dataName}`, "");
    return node;
  }

  function createCircle(className) {
    const circle = document.createElementNS(svgNamespace, "circle");
    circle.setAttribute("class", className);
    circle.setAttribute("cx", "22");
    circle.setAttribute("cy", "22");
    circle.setAttribute("r", "19");
    return circle;
  }

  function setText(node, value) {
    if (node && node.textContent !== String(value ?? "")) {
      node.textContent = String(value ?? "");
    }
  }

  function setAttribute(node, name, value) {
    const text = String(value ?? "");
    if (node && node.getAttribute(name) !== text) node.setAttribute(name, text);
  }

  function setHidden(node, hidden) {
    if (node && node.hidden !== hidden) node.hidden = hidden;
  }

  function setData(node, key, value) {
    const text = String(value ?? "");
    if (node.dataset[key] !== text) node.dataset[key] = text;
  }

  function createBadge(className, play = false) {
    const badge = createElement("span", `${className} queue-order`);
    badge.setAttribute("aria-hidden", "true");
    const label = createElement("span", "queue-badge-label");
    label.hidden = play;
    badge.appendChild(label);
    if (play) {
      const icon = document.createElementNS(svgNamespace, "svg");
      icon.setAttribute("class", "queue-badge-play");
      icon.setAttribute("viewBox", "0 0 24 24");
      icon.setAttribute("fill", "currentColor");
      const path = document.createElementNS(svgNamespace, "path");
      path.setAttribute("d", "M8 5v14l11-7z");
      icon.appendChild(path);
      badge.appendChild(icon);
    }
    const error = document.createElementNS(svgNamespace, "svg");
    error.setAttribute("class", "queue-badge-error");
    error.setAttribute("viewBox", "0 0 24 24");
    error.setAttribute("fill", "none");
    error.setAttribute("stroke", "currentColor");
    error.setAttribute("stroke-width", "2");
    error.setAttribute("stroke-linecap", "round");
    error.setAttribute("stroke-linejoin", "round");
    const cross = document.createElementNS(svgNamespace, "path");
    cross.setAttribute("d", "M18 6L6 18M6 6l12 12");
    error.appendChild(cross);
    badge.appendChild(error);
    return badge;
  }

  function setCacheState(node, status) {
    if (!node) {
      return;
    }
    const normalized = status === "queued" ? "pending" : status;
    const cacheState = ["pending", "downloading", "failed", "ready"].includes(normalized) ? normalized : "";
    if (node.dataset.cacheState !== cacheState) node.dataset.cacheState = cacheState;
    const badge = node.querySelector(".queue-order");
    if (badge && badge.dataset.cacheState !== cacheState) badge.dataset.cacheState = cacheState;
  }

  function ensureOverlay(root) {
    if (!root) {
      return null;
    }
    // Only the root's own overlay: a nested announcement (the Host's network/
    // dual-screen next-song list inside the player frame) is a separate overlay.
    const existing = Array.from(root.children || []).find((child) => child.classList?.contains("player-delay-overlay"));
    if (existing) {
      return existing;
    }

    const overlay = createElement("div", "player-delay-overlay hidden");
    overlay.setAttribute("aria-live", "polite");
    overlay.setAttribute("aria-hidden", "true");
    overlay.dataset.presentationOverlay = "true";

    const card = createElement("div", "player-delay-card");
    const head = createElement("div", "player-delay-head");
    const heading = createDataElement("p", "player-delay-heading", "delay-heading");
    const countdown = createDataElement("div", "player-delay-countdown", "delay-countdown");
    const ring = document.createElementNS(svgNamespace, "svg");
    ring.setAttribute("class", "player-delay-count-ring");
    ring.setAttribute("viewBox", "0 0 44 44");
    ring.setAttribute("aria-hidden", "true");
    ring.append(createCircle("player-delay-count-track"), createCircle("player-delay-count-progress"));
    const countText = createElement("span", "player-delay-count-text");
    const count = createDataElement("span", "", "delay-count");
    count.textContent = "0";
    countText.append(count, document.createTextNode("s"));
    countdown.append(ring, countText);
    head.append(heading, countdown);

    const nowRow = createElement("div", "player-delay-now-row");
    const playIcon = createBadge("player-delay-play-icon", true);
    // Cover nodes are inert unless the optional playback ambience is enabled.
    const nowCover = createCover();
    const backdrop = createCover("player-delay-backdrop");
    overlay.appendChild(backdrop);
    nowRow.append(
      nowCover,
      playIcon,
      createDataElement("p", "player-delay-song-title", "delay-next-title"),
      createDataElement("p", "player-delay-requester", "delay-next-requester"),
      createDataElement("p", "player-delay-duration", "delay-next-duration"),
    );

    const queueHeading = createDataElement(
      "p",
      "player-delay-section-title",
      "delay-queue-heading",
    );
    const list = createDataElement("div", "player-delay-list", "delay-list");
    const total = createDataElement("p", "player-delay-total", "delay-total");
    card.append(head, nowRow, queueHeading, list, total);
    overlay.appendChild(card);
    root.appendChild(overlay);
    return overlay;
  }

  function createCover(className = "player-delay-cover") {
    const image = createElement("img", className);
    image.alt = "";
    image.setAttribute("aria-hidden", "true");
    image.referrerPolicy = "no-referrer";
    image.loading = "lazy";
    image.onerror = () => {
      if (!image.complete || image.naturalWidth) return;
      image.hidden = true;
      if (image.classList.contains("player-delay-cover")) image.parentElement?.classList.remove("has-cover");
    };
    image.hidden = true;
    return image;
  }

  function setCover(image, url) {
    if (!image) return;
    const source = String(url || "");
    if ((image.getAttribute("src") || "") !== source) {
      if (source) image.setAttribute("src", source);
      else image.removeAttribute("src");
    }
    const visible = Boolean(source) && !(image.complete && image.naturalWidth === 0);
    setHidden(image, !visible);
    return visible;
  }

  function createQueueRow(row) {
    const item = createElement("div", "player-delay-list-row");
    const indexNode = createBadge("player-delay-list-index");
    const cover = createCover();
    item.classList.toggle("has-cover", setCover(cover, row?.cover));
    const title = createElement("p", "player-delay-song-title");
    title.textContent = String(row?.title ?? "");
    const requester = createElement("p", "player-delay-requester");
    requester.textContent = String(row?.requester ?? "");
    const duration = createElement("p", "player-delay-duration");
    duration.textContent = String(row?.duration ?? "");
    item.append(indexNode, cover, title, requester, duration);
    return item;
  }

  function renderOverlay(overlay, model, options = {}) {
    if (!overlay) {
      return;
    }
    const visible = Boolean(model?.visible);
    const now = Number.isFinite(Number(options.now)) ? Number(options.now) : Date.now();
    const deadline = Math.max(0, Number(model?.deadline || 0));
    const durationMs = Math.max(1000, Number(model?.durationMs || 0));
    const remainingMs = visible ? Math.max(0, deadline - now) : 0;
    const remainingSeconds = Math.max(0, Math.ceil(remainingMs / 1000));
    const progress = Math.max(0, Math.min(1, remainingMs / durationMs));

    setText(overlay.querySelector("[data-delay-heading]"), model?.heading);
    setText(overlay.querySelector("[data-delay-count]"), remainingSeconds);
    setText(overlay.querySelector("[data-delay-next-title]"), model?.title);
    setText(overlay.querySelector("[data-delay-next-requester]"), model?.requester);
    setText(overlay.querySelector("[data-delay-next-duration]"), model?.duration);
    setCacheState(overlay.querySelector(".player-delay-now-row"), model?.cacheStatus);
    const hasCover = setCover(overlay.querySelector(".player-delay-now-row > .player-delay-cover"), model?.cover);
    overlay.querySelector(".player-delay-now-row")?.classList.toggle("has-cover", hasCover);
    setCover(overlay.querySelector(".player-delay-backdrop"), model?.cover);
    const primaryBadge = overlay.querySelector(".player-delay-play-icon");
    if (primaryBadge) {
      const numbered = options.primaryIndex !== undefined;
      primaryBadge.classList.toggle("is-empty", numbered && options.primaryIndex === null);
      setHidden(primaryBadge.querySelector(".queue-badge-label"), !numbered);
      setText(primaryBadge.querySelector(".queue-badge-label"), numbered ? options.primaryIndex : "");
      const playIcon = primaryBadge.querySelector(".queue-badge-play");
      if (numbered) setAttribute(playIcon, "hidden", "");
      else if (playIcon.hasAttribute("hidden")) playIcon.removeAttribute("hidden");
    }
    const queueHeading = overlay.querySelector("[data-delay-queue-heading]");
    setText(queueHeading, model?.queueHeading);
    setHidden(queueHeading, !model?.queueHeading);
    setText(overlay.querySelector("[data-delay-total]"), model?.totalText);
    const ringOffset = String(119.38 * (1 - progress));
    if (overlay.style.getPropertyValue?.("--delay-ring-offset") !== ringOffset) {
      overlay.style.setProperty("--delay-ring-offset", ringOffset);
    }
    overlay.classList.toggle("is-compact", Boolean(options.compact));

    const countdown = overlay.querySelector("[data-delay-countdown]");
    if (countdown) {
      setAttribute(countdown, "aria-label", model?.countdownLabel);
    }
    const list = overlay.querySelector("[data-delay-list]");
    if (list) {
      const rows = Array.isArray(model?.rows) ? model.rows.slice(0, 5) : [];
      const rowsSignature = JSON.stringify({
        rows: rows.map((row) => ({ title: row?.title, requester: row?.requester, duration: row?.duration, cover: row?.cover })),
        emptyText: String(model?.emptyText || ""),
        remainingText: String(model?.remainingText || ""),
      });
      if (list.dataset.presentationRows !== rowsSignature) {
        const nodes = rows.map((row) => createQueueRow(row));
        if (!nodes.length && model?.emptyText) {
          const empty = createElement("div", "player-delay-list-more");
          empty.textContent = String(model.emptyText);
          nodes.push(empty);
        }
        if (model?.remainingText) {
          const remaining = createElement("div", "player-delay-list-more");
          remaining.textContent = String(model.remainingText);
          nodes.push(remaining);
        }
        list.replaceChildren(...nodes);
        list.dataset.presentationRows = rowsSignature;
      }
      // Cache-only paints retain the existing row nodes and geometry.
      rows.forEach((row, index) => {
        const node = list.children[index];
        setCacheState(node, row?.cacheStatus);
        setText(node.querySelector(".queue-badge-label"), index + (options.primaryIndex ? options.primaryIndex + 1 : 1));
      });
    }

    if (options.manageVisibility !== false) {
      overlay.classList.toggle("hidden", !visible);
      overlay.classList.toggle("is-visible", visible);
      if (overlay.classList.contains("is-entering") || overlay.classList.contains("is-leaving")) {
        overlay.classList.remove("is-entering", "is-leaving");
      }
      setAttribute(overlay, "aria-hidden", !visible);
    }
  }

  function renderScene(root, scene, options = {}) {
    if (!root || !scene) {
      return null;
    }
    setData(root, "presentationGeneration", scene.generation || 0);
    setData(root, "presentationRevision", scene.revision || 0);
    setData(root, "presentationItemIdentity", scene.currentItemIdentity || "");
    setData(root, "presentationTitle", scene.title || "");
    const overlay = ensureOverlay(root);
    renderOverlay(overlay, scene.overlay || { visible: false }, options);
    if (options.showDownloadProgress) renderDownloadProgress(root, scene);
    else {
      const download = root.querySelector(".presentation-download-status");
      if (download && !download.hidden) download.hidden = true;
    }
    return overlay;
  }

  function renderDownloadProgress(root, scene) {
    let panel = root.querySelector(".presentation-download-status");
    if (!panel) {
      panel = createElement("section", "presentation-download-status");
      panel.setAttribute("role", "status");
      panel.setAttribute("aria-live", "polite");
      panel.append(
        createDataElement("p", "presentation-download-title", "download-title"),
        createDataElement("p", "presentation-download-detail", "download-detail"),
        createElement("progress"),
      );
      root.appendChild(panel);
    }
    const metadata = scene.displayMetadata || {};
    const hidden = !scene.currentItemIdentity || !metadata.cacheDetail
      || !["pending", "downloading", "failed"].includes(metadata.cacheStatus);
    if (panel.hidden !== hidden) panel.hidden = hidden;
    for (const [selector, value] of [["[data-download-title]", scene.title],
      ["[data-download-detail]", metadata.cacheDetail]]) {
      const node = panel.querySelector(selector);
      if (node.textContent !== value) setText(node, value);
    }
    const progress = panel.querySelector("progress");
    if (progress.max !== 100) progress.max = 100;
    const hideProgress = metadata.cacheStatus !== "downloading";
    if (progress.hidden !== hideProgress) progress.hidden = hideProgress;
    if (metadata.cacheProgress === null || metadata.cacheProgress === undefined) {
      if (progress.hasAttribute("value")) progress.removeAttribute("value");
    } else if (!progress.hasAttribute("value") || progress.value !== metadata.cacheProgress) {
      progress.value = metadata.cacheProgress;
    }
    setAttribute(progress, "aria-label", metadata.cacheDetail);
  }

  return {
    keepVideoLocal,
    ensureOverlay,
    renderOverlay,
    renderScene,
  };
});
