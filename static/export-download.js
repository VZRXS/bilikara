// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function (root, factory) {
  const api = factory(root);
  if (typeof module === "object" && module.exports) {
    module.exports = api;
  }
  if (root) {
    root.BilikaraExportDownload = api;
  }
}(typeof globalThis !== "undefined" ? globalThis : this, function (root) {
  "use strict";

  const MAX_EXPORT_DIAGNOSTICS = 64;

  function normalizedErrorMessage(error, fallback) {
    if (typeof error === "string" && error.trim()) {
      return error.trim();
    }
    if (error && typeof error.message === "string" && error.message.trim()) {
      return error.message.trim();
    }
    return String(fallback || "").trim();
  }

  function nativeDownloadStatus(result, fallback) {
    if (result && typeof result === "object") {
      const status = result.status;
      if (status === "saved" || status === "cancelled") {
        return status;
      }
      if (status === "failed") {
        throw new Error(normalizedErrorMessage(result.errorMessage || result.errorCode, fallback));
      }
    }
    throw new Error(normalizedErrorMessage(null, fallback));
  }

  function filenameFromContentDisposition(headerValue, fallback) {
    const value = String(headerValue || "");
    const quotedMatch = value.match(/filename="([^"]+)"/i);
    if (quotedMatch) {
      return quotedMatch[1];
    }
    const plainMatch = value.match(/filename=([^;]+)/i);
    return plainMatch ? plainMatch[1].trim() : fallback;
  }

  async function responseErrorMessage(response, fallback) {
    try {
      const payload = await response.json();
      return normalizedErrorMessage(payload?.error, fallback);
    } catch {
      return normalizedErrorMessage(null, fallback);
    }
  }

  function sanitizeExportDiagnosticEntry(rawEntry) {
    if (!rawEntry || typeof rawEntry !== "object") {
      return null;
    }
    const timestamp = typeof rawEntry.timestamp === "string" && rawEntry.timestamp.trim()
      ? rawEntry.timestamp.trim()
      : new Date().toISOString();
    const surface = ["host", "remote", "local"].includes(rawEntry.surface)
      ? rawEntry.surface
      : "host";
    const runtime = ["tauri", "browser"].includes(rawEntry.runtime)
      ? rawEntry.runtime
      : "browser";
    const format = rawEntry.format ? String(rawEntry.format).trim().toLowerCase() : null;
    const source = rawEntry.source ? String(rawEntry.source).trim().toLowerCase() : null;
    const pageSize = typeof rawEntry.pageSize === "number" && !isNaN(rawEntry.pageSize)
      ? Math.floor(rawEntry.pageSize)
      : (rawEntry.pageSize ? parseInt(rawEntry.pageSize, 10) || null : null);
    const stage = rawEntry.stage ? String(rawEntry.stage).trim() : null;
    const status = ["saved", "cancelled", "failed"].includes(rawEntry.status)
      ? rawEntry.status
      : null;
    const httpStatus = typeof rawEntry.httpStatus === "number" && !isNaN(rawEntry.httpStatus)
      ? Math.floor(rawEntry.httpStatus)
      : null;
    const contentType = rawEntry.contentType ? String(rawEntry.contentType).trim() : null;
    const bytes = typeof rawEntry.bytes === "number" && !isNaN(rawEntry.bytes)
      ? Math.floor(rawEntry.bytes)
      : null;
    const filenameExtension = rawEntry.filenameExtension ? String(rawEntry.filenameExtension).trim().toLowerCase() : null;
    const elapsedMs = typeof rawEntry.elapsedMs === "number" && !isNaN(rawEntry.elapsedMs)
      ? Math.max(0, Math.floor(rawEntry.elapsedMs))
      : null;

    let stageTimings = null;
    if (Array.isArray(rawEntry.stageTimings)) {
      stageTimings = rawEntry.stageTimings
        .filter((item) => item && typeof item === "object" && typeof item.stage === "string")
        .slice(0, 16)
        .map((item) => ({
          stage: String(item.stage).trim(),
          elapsedMs: typeof item.elapsedMs === "number" && !isNaN(item.elapsedMs)
            ? Math.max(0, Math.floor(item.elapsedMs))
            : 0,
        }));
    }

    const errorCode = rawEntry.errorCode ? String(rawEntry.errorCode).trim().slice(0, 256) : null;
    const errorMessage = rawEntry.errorMessage ? String(rawEntry.errorMessage).trim().slice(0, 256) : null;

    return {
      timestamp,
      surface,
      runtime,
      format,
      source,
      pageSize,
      stage,
      status,
      httpStatus,
      contentType,
      bytes,
      filenameExtension,
      elapsedMs,
      stageTimings,
      errorCode,
      errorMessage,
    };
  }

  function createExportDiagnosticRing(maxCapacity = MAX_EXPORT_DIAGNOSTICS) {
    const limit = Math.max(1, Math.min(64, Math.floor(maxCapacity || MAX_EXPORT_DIAGNOSTICS)));
    let ring = [];

    return {
      push(rawEntry) {
        const sanitized = sanitizeExportDiagnosticEntry(rawEntry);
        if (!sanitized) {
          return;
        }
        ring.push(sanitized);
        if (ring.length > limit) {
          ring = ring.slice(-limit);
        }
      },
      snapshot() {
        return ring.map((entry) => ({
          ...entry,
          stageTimings: entry.stageTimings ? entry.stageTimings.map((t) => ({ ...t })) : null,
        }));
      },
      clear() {
        ring = [];
      },
      length() {
        return ring.length;
      },
    };
  }

  const defaultRing = createExportDiagnosticRing(MAX_EXPORT_DIAGNOSTICS);

  function recordExportDiagnostic(entry) {
    defaultRing.push(entry);
  }

  function getExportDiagnosticsSnapshot() {
    return defaultRing.snapshot();
  }

  function clearExportDiagnostics() {
    defaultRing.clear();
  }

  async function downloadBrowserFile(url, options = {}, environment = {}) {
    const fetchRef = environment.fetch || root?.fetch?.bind(root);
    const documentRef = environment.document || root?.document;
    const urlRef = environment.URL || root?.URL;
    const schedule = environment.setTimeout || root?.setTimeout?.bind(root);
    const fallbackMessage = String(options.fallbackMessage || "");
    const startTime = Date.now();
    const surface = options.surface || "host";
    const format = options.format || null;
    const source = options.source || null;
    const pageSize = options.pageSize || null;

    if (typeof fetchRef !== "function"
      || !documentRef?.body
      || typeof documentRef.createElement !== "function"
      || typeof urlRef?.createObjectURL !== "function"
      || typeof urlRef?.revokeObjectURL !== "function"
      || typeof schedule !== "function") {
      const errMessage = normalizedErrorMessage(null, fallbackMessage);
      recordExportDiagnostic({
        timestamp: new Date().toISOString(),
        surface,
        runtime: "browser",
        format,
        source,
        pageSize,
        stage: "validate_environment",
        status: "failed",
        errorCode: "INVALID_ENVIRONMENT",
        errorMessage: errMessage,
        elapsedMs: Date.now() - startTime,
      });
      throw new Error(errMessage);
    }

    let response;
    let fetchStatus = null;
    let contentType = null;
    try {
      response = await fetchRef(url, {
        cache: "no-store",
        credentials: "same-origin",
        headers: options.headers || {},
      });
      fetchStatus = response.status;
      contentType = response.headers?.get?.("Content-Type") || null;
    } catch (error) {
      const errMessage = normalizedErrorMessage(error, fallbackMessage);
      recordExportDiagnostic({
        timestamp: new Date().toISOString(),
        surface,
        runtime: "browser",
        format,
        source,
        pageSize,
        stage: "request_backend",
        status: "failed",
        errorCode: "FETCH_FAILED",
        errorMessage: errMessage,
        elapsedMs: Date.now() - startTime,
      });
      throw new Error(errMessage);
    }

    if (!response.ok) {
      const errMessage = await responseErrorMessage(response, fallbackMessage);
      recordExportDiagnostic({
        timestamp: new Date().toISOString(),
        surface,
        runtime: "browser",
        format,
        source,
        pageSize,
        stage: "validate_response",
        status: "failed",
        httpStatus: fetchStatus,
        contentType,
        errorCode: "HTTP_ERROR",
        errorMessage: errMessage,
        elapsedMs: Date.now() - startTime,
      });
      throw new Error(errMessage);
    }

    let blob;
    try {
      blob = await response.blob();
    } catch (error) {
      const errMessage = normalizedErrorMessage(error, fallbackMessage);
      recordExportDiagnostic({
        timestamp: new Date().toISOString(),
        surface,
        runtime: "browser",
        format,
        source,
        pageSize,
        stage: "read_blob",
        status: "failed",
        httpStatus: fetchStatus,
        contentType,
        errorCode: "BLOB_FAILED",
        errorMessage: errMessage,
        elapsedMs: Date.now() - startTime,
      });
      throw new Error(errMessage);
    }

    const filename = filenameFromContentDisposition(
      response.headers?.get?.("Content-Disposition"),
      options.fallbackFilename || "download.bin",
    );
    const extMatch = filename.match(/\.([a-zA-Z0-9]+)$/);
    const filenameExtension = extMatch ? extMatch[1].toLowerCase() : null;

    const downloadUrl = urlRef.createObjectURL(blob);
    const link = documentRef.createElement("a");
    try {
      link.href = downloadUrl;
      link.download = filename;
      link.rel = "noopener";
      documentRef.body.appendChild(link);
      link.click();
    } finally {
      link.remove();
      schedule(() => urlRef.revokeObjectURL(downloadUrl), 1000);
    }

    recordExportDiagnostic({
      timestamp: new Date().toISOString(),
      surface,
      runtime: "browser",
      format,
      source,
      pageSize,
      stage: "complete",
      status: "saved",
      httpStatus: fetchStatus || 200,
      contentType,
      bytes: blob?.size || null,
      filenameExtension,
      elapsedMs: Date.now() - startTime,
    });

    return true;
  }

  function isTauriCommandNotFoundError(error) {
    const msg = (
      typeof error === "string"
        ? error
        : error && typeof error.message === "string"
          ? error.message
          : ""
    ).toLowerCase();

    if (!msg.includes("save_backend_download")) {
      return false;
    }

    const patterns = [
      /command\s+['"]?save_backend_download['"]?\s+not\s+found/,
      /unknown\s+command\s+['"]?save_backend_download['"]?/,
    ];
    return patterns.some((re) => re.test(msg));
  }

  function hasOwnProp(obj, prop) {
    return Object.prototype.hasOwnProperty.call(obj, prop);
  }

  function isValidNativeDownloadResult(result) {
    if (!result || typeof result !== "object" || Array.isArray(result)) {
      return false;
    }

    const requiredKeys = [
      "status",
      "stage",
      "format",
      "source",
      "pageSize",
      "httpStatus",
      "contentType",
      "bytes",
      "filenameExtension",
      "elapsedMs",
      "stageTimings",
      "errorCode",
      "errorMessage",
    ];

    for (const key of requiredKeys) {
      if (!hasOwnProp(result, key)) {
        return false;
      }
    }

    if (!["saved", "cancelled", "failed"].includes(result.status)) {
      return false;
    }

    if (typeof result.stage !== "string" || result.stage.trim() === "") {
      return false;
    }

    if (typeof result.elapsedMs !== "number" || !Number.isFinite(result.elapsedMs) || result.elapsedMs < 0) {
      return false;
    }

    if (!Array.isArray(result.stageTimings)) {
      return false;
    }

    for (const timing of result.stageTimings) {
      if (!timing || typeof timing !== "object" || Array.isArray(timing)) {
        return false;
      }
      if (!hasOwnProp(timing, "stage") || !hasOwnProp(timing, "elapsedMs")) {
        return false;
      }
      if (typeof timing.stage !== "string" || timing.stage.trim() === "") {
        return false;
      }
      if (typeof timing.elapsedMs !== "number" || !Number.isFinite(timing.elapsedMs) || timing.elapsedMs < 0) {
        return false;
      }
    }

    if (result.format !== null && typeof result.format !== "string") {
      return false;
    }
    if (result.source !== null && typeof result.source !== "string") {
      return false;
    }
    if (result.pageSize !== null && (typeof result.pageSize !== "number" || !Number.isFinite(result.pageSize) || result.pageSize < 0)) {
      return false;
    }
    if (result.httpStatus !== null && (!Number.isInteger(result.httpStatus))) {
      return false;
    }
    if (result.contentType !== null && typeof result.contentType !== "string") {
      return false;
    }
    if (result.bytes !== null && (typeof result.bytes !== "number" || !Number.isFinite(result.bytes) || result.bytes < 0)) {
      return false;
    }
    if (result.filenameExtension !== null && typeof result.filenameExtension !== "string") {
      return false;
    }
    if (result.errorCode !== null && typeof result.errorCode !== "string") {
      return false;
    }
    if (result.errorMessage !== null && typeof result.errorMessage !== "string") {
      return false;
    }

    if (result.status === "saved") {
      if (result.stage !== "complete") {
        return false;
      }
      if (typeof result.httpStatus !== "number" || result.httpStatus < 200 || result.httpStatus > 299) {
        return false;
      }
      if (typeof result.contentType !== "string" || result.contentType.trim() === "") {
        return false;
      }
      if (typeof result.bytes !== "number" || !Number.isFinite(result.bytes) || result.bytes < 0) {
        return false;
      }
      if (typeof result.filenameExtension !== "string" || result.filenameExtension.trim() === "") {
        return false;
      }
      if (result.errorCode !== null || result.errorMessage !== null) {
        return false;
      }
    } else if (result.status === "cancelled") {
      if (result.stage !== "choose_destination") {
        return false;
      }
      if (result.errorCode !== null || result.errorMessage !== null) {
        return false;
      }
      if (
        result.httpStatus !== null ||
        result.contentType !== null ||
        result.bytes !== null ||
        result.filenameExtension !== null
      ) {
        return false;
      }
    } else if (result.status === "failed") {
      if (result.stage === "complete") {
        return false;
      }
      if (typeof result.errorCode !== "string" || result.errorCode.trim() === "") {
        return false;
      }
      if (typeof result.errorMessage !== "string" || result.errorMessage.trim() === "") {
        return false;
      }
    }

    return true;
  }

  // Range check shown before an export on the Host and every Remote. Rows keep
  // the order of the Rust export (native_host/exports.rs `project`):
  // chronological, equal timestamps in snapshot order, missing timestamps last.
  // Archived sessions are not in the client snapshot, so they get no preview.
  function exportPreviewModel(data, source, translate = root?.t) {
    // A restricted LAN session receives only the eligible rating window
    // in session_played. The Host has counted and ordered the full export.
    const preview = source === "played" && data?.played_export_preview;
    if (Number.isSafeInteger(preview?.count) && preview.count >= 0 && Array.isArray(preview.titles)) {
      return {count: preview.count, titles: preview.titles.slice(0, 2)};
    }
    const entries = source === "history" ? data?.history
      : source === "played" ? data?.session_played : null;
    if (!Array.isArray(entries)) {
      return null;
    }
    const field = source === "history" ? "requested_at" : "played_at";
    const rows = entries.map((entry, index) => {
      const at = Number(entry?.[field]);
      return { entry, index, at: Number.isFinite(at) && at > 0 ? at : 0 };
    });
    rows.sort((a, b) => {
      if (a.at && b.at) return a.at - b.at || a.index - b.index;
      if (Boolean(a.at) !== Boolean(b.at)) return a.at ? -1 : 1;
      return a.index - b.index;
    });
    return {
      count: rows.length,
      titles: rows.slice(0, 2)
        .map(({ entry }) => {
          // A LAN row has no media_source. Its key marks it in every list.
          if (entry?.media_source?.provider !== "local" && !String(entry?.key || "").startsWith("local:")) {
            return String(entry?.display_title || entry?.title || "").trim();
          }
          const song = entry.title || entry.display_title || "";
          const key = "localVideo.tab";
          const label = typeof translate === "function" ? translate(key) : "";
          return label && label !== key ? `${song}（${label}）` : song;
        })
        .filter(Boolean),
    };
  }

  function createExportPreview(doc = root?.document) {
    const preview = doc.createElement("div");
    preview.className = "export-preview";
    preview.hidden = true;
    const sheet = doc.createElement("span");
    sheet.className = "export-preview-sheet";
    sheet.setAttribute("aria-hidden", "true");
    for (let index = 0; index < 4; index += 1) {
      sheet.appendChild(doc.createElement("i"));
    }
    const copy = doc.createElement("div");
    copy.className = "export-preview-copy";
    const count = doc.createElement("strong");
    count.className = "export-preview-count";
    copy.appendChild(count);
    for (let index = 0; index < 2; index += 1) {
      const entry = doc.createElement("span");
      entry.className = "export-preview-entry";
      copy.appendChild(entry);
    }
    preview.append(sheet, copy);
    return preview;
  }

  // Updates text in place, so unrelated snapshots keep the node and geometry.
  function renderExportPreview(preview, model, translate) {
    if (!preview) {
      return;
    }
    const hidden = !model;
    if (preview.hidden !== hidden) preview.hidden = hidden;
    if (hidden) {
      return;
    }
    const countText = String(translate("history.exportPreviewCount", {count: model.count}) || "{count}")
      .replace("{count}", String(model.count));
    const count = preview.querySelector(".export-preview-count");
    if (count && count.textContent !== countText) count.textContent = countText;
    preview.querySelectorAll(".export-preview-entry").forEach((entry, index) => {
      const title = model.titles[index] || "";
      if (entry.textContent !== title) entry.textContent = title;
      if (entry.hidden !== !title) entry.hidden = !title;
    });
  }

  // A range known to hold no songs would only save an empty file. Archived
  // sessions have no model, so their formats stay available.
  function syncExportActions(buttons, model) {
    const actions = buttons.filter(Boolean);
    if (actions.some(button => button.getAttribute("aria-busy") === "true")) return;
    for (const button of actions) {
      if (model?.count === 0) {
        button.dataset.exportEmpty = "true";
        button.disabled = true;
      } else if (button.dataset.exportEmpty) {
        delete button.dataset.exportEmpty;
        button.disabled = false;
      }
    }
  }

  return {
    clearExportDiagnostics,
    createExportPreview,
    syncExportActions,
    exportPreviewModel,
    renderExportPreview,
    createExportDiagnosticRing,
    downloadBrowserFile,
    filenameFromContentDisposition,
    getExportDiagnosticsSnapshot,
    isTauriCommandNotFoundError,
    isValidNativeDownloadResult,
    nativeDownloadStatus,
    normalizedErrorMessage,
    recordExportDiagnostic,
    sanitizeExportDiagnosticEntry,
  };
}));
