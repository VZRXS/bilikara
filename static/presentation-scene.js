// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function initPresentationScene(globalScope, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) {
    module.exports = api;
  }
  globalScope.BilikaraPresentationScene = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function createPresentationSceneApi() {
  "use strict";

  const supportedThemes = new Set(["light", "dark", "blue"]);
  const maxOverlayRows = 8;

  /** @param {unknown} value @param {number} fallback */
  function finiteNumber(value, fallback = 0) {
    const numeric = Number(value);
    return Number.isFinite(numeric) ? numeric : fallback;
  }

  /** @param {unknown} value */
  function text(value) {
    return String(value ?? "");
  }

  function normalizeCacheStatus(value) {
    const status = value === "queued" ? "pending" : value;
    return ["pending", "downloading", "failed", "ready"].includes(status) ? status : "";
  }

  /**
   * @typedef {Object} PresentationOverlayRow
   * @property {string} title
   * @property {string} requester
   * @property {string} duration
   * @property {string} cacheStatus
   */

  /**
   * @typedef {Object} PresentationScene
   * @property {number} generation
   * @property {number} revision
   * @property {string} currentItemIdentity
   * @property {string} title
   * @property {string} videoUrl
   * @property {{requester: string, duration: string, detail: string, cacheStatus: string, cacheDetail: string, cacheProgress: number|null}} displayMetadata
   * @property {"light"|"dark"|"blue"} theme
   * @property {"zh"|"en"|"ja"} language
   * @property {Object|null} overlay
   */

  function normalizeOverlay(candidate) {
    if (!candidate || typeof candidate !== "object") {
      return null;
    }
    const rows = Array.isArray(candidate.rows)
      ? candidate.rows.slice(0, maxOverlayRows).map((row) => ({
        title: text(row?.title),
        requester: text(row?.requester),
        duration: text(row?.duration),
        cacheStatus: normalizeCacheStatus(row?.cacheStatus),
        cover: text(row?.cover),
      }))
      : [];
    return {
      visible: Boolean(candidate.visible),
      heading: text(candidate.heading),
      countdownLabel: text(candidate.countdownLabel),
      deadline: Math.max(0, finiteNumber(candidate.deadline)),
      durationMs: Math.max(0, finiteNumber(candidate.durationMs)),
      title: text(candidate.title),
      requester: text(candidate.requester),
      duration: text(candidate.duration),
      cacheStatus: normalizeCacheStatus(candidate.cacheStatus),
      cover: text(candidate.cover),
      queueHeading: text(candidate.queueHeading),
      rows,
      emptyText: text(candidate.emptyText),
      totalText: text(candidate.totalText),
    };
  }

  /** @param {unknown} candidate @returns {PresentationScene} */
  function normalizePresentationScene(candidate) {
    const scene = candidate && typeof candidate === "object" ? candidate : {};
    const metadata = scene.displayMetadata && typeof scene.displayMetadata === "object"
      ? scene.displayMetadata
      : {};
    return {
      generation: Math.max(0, Math.trunc(finiteNumber(scene.generation))),
      revision: Math.max(0, Math.trunc(finiteNumber(scene.revision))),
      currentItemIdentity: text(scene.currentItemIdentity),
      title: text(scene.title),
      videoUrl: text(scene.videoUrl),
      ...(scene.nativeOutput===true?{nativeOutput:true,nativeOutputPeriod:Math.max(0,Math.trunc(finiteNumber(scene.nativeOutputPeriod)))}:{}),
      // Host engine composites one decoded stream into this window natively.
      ...(scene.nativeSurface===true&&scene.nativeOutput!==true?{nativeSurface:true}:{}),
      displayMetadata: {
        requester: text(metadata.requester),
        duration: text(metadata.duration),
        detail: text(metadata.detail),
        cacheStatus: normalizeCacheStatus(metadata.cacheStatus),
        cacheDetail: text(metadata.cacheDetail),
        cacheProgress: metadata.cacheProgress !== null && metadata.cacheProgress !== undefined
          && Number.isFinite(Number(metadata.cacheProgress))
          ? Math.max(0, Math.min(100, Number(metadata.cacheProgress))) : null,
      },
      theme: supportedThemes.has(scene.theme) ? scene.theme : "light",
      language: ["zh", "en", "ja"].includes(scene.language) ? scene.language : "zh",
      ambience: scene.ambience === true,
      overlay: normalizeOverlay(scene.overlay),
    };
  }

  return {
    maxOverlayRows,
    normalizeOverlay,
    normalizePresentationScene,
  };
});
