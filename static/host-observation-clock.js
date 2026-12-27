// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Host observation timing only; no playback controls or media ownership. */
(function (global) {
  "use strict";
  const limits = Object.freeze({ samples: 4, probeIntervalMs: 250, maxRttMs: 20, maxCalibrationAgeMs: 30000,
    calibrationMarginMs: 2000, refreshAgeMs: 20000,
    maxSampleSpanMs: 5, refreshMs: 5000, keepWarmMs: 15000, hiddenWarmMs: 20000,
    historySamples: 16, requestTimeoutMs: 1000, maxBackoffMs: 60000 });
  const finite = value => typeof value === "number" && Number.isFinite(value);
  // Rust checks calibration age plus POST transit/queueing against 30s.
  const maxCaptureAgeMs = limits.maxCalibrationAgeMs - limits.calibrationMarginMs;

  class HostClock {
    constructor(ctx = {}) {
      this.now = ctx.now || (() => global.performance.now());
      this.later = ctx.setTimeout || global.setTimeout.bind(global);
      this.cancelTimer = ctx.clearTimeout || global.clearTimeout.bind(global);
      this.document = ctx.document || global.document;
      this.window = ctx.window || global;
      // Resolved lazily after app.js has loaded; preserves its iOS JSON bridge
      // even when a settings snapshot enables idle warming before any capture.
      this.request = ctx.request || ((url, options) => typeof global.fetchHostApi === "function"
        ? global.fetchHostApi(url, options) : global.fetch(url, options));
      this.enabled = false;
      this.best = null;
      this.calibrations = [];
      this.version = 0;
      this.lastAttempt = -Infinity;
      this.timer = null;
      this.pacing = null;
      this.nextProbeAt = -Infinity;
      this.retryAt = -Infinity;
      this.backoffMs = limits.refreshMs;
      this.refreshNeeded = false;
      this.inFlight = null;
      this.destroyed = false;
      this.suspended = false;
      this.blocked = false;
      this.onVisibility = () => {
        if (this.document?.hidden) { this.cancelWork(); this.scheduleWarm(); return; }
        this.invalidate();
        if (this.enabled) this.synchronize();
      };
      this.onResume = () => { this.suspended = false; this.onVisibility(); };
      // Leaving the page (navigation, close, bfcache) starts no further probe;
      // a request already in flight settles into the existing catch.
      this.onPageHide = () => { this.suspended = true; this.cancelWork(); };
      this.window?.addEventListener?.("pagehide", this.onPageHide);
      this.document?.addEventListener?.("visibilitychange", this.onVisibility);
      this.window?.addEventListener?.("pageshow", this.onResume);
      this.window?.addEventListener?.("focus", this.onResume);
      const Observer = ctx.MutationObserver || global.MutationObserver;
      const toggle = this.document?.getElementById?.("ear-monitor-host-toggle");
      const group = this.document?.getElementById?.("ear-monitor-host-settings");
      if (typeof Observer === "function" && toggle) {
        this.permissionObserver = new Observer(() => {
          if (group?.hidden) { this.setEnabled(false); return; }
          const value = toggle.getAttribute("aria-checked");
          if (value === "true" || value === "false") this.setEnabled(value === "true");
        });
        this.permissionObserver.observe(toggle, { attributes: true, attributeFilter: ["aria-checked"] });
      }
    }

    cancelWork() {
      this.version++;
      // Invalidating ownership never cancels a network request. Keep its slot
      // until fetch and JSON parsing settle, and discard its obsolete result.
      if (this.pacing) {
        this.cancelTimer(this.pacing.timer);
        this.pacing.resolve();
        this.pacing = null;
      }
      if (this.timer !== null) this.cancelTimer(this.timer);
      this.timer = null;
    }

    invalidate() {
      this.cancelWork();
      this.best = null;
      this.calibrations = [];
      this.lastAttempt = -Infinity;
      this.blocked = false;
      this.refreshNeeded = false;
    }

    setEnabled(enabled) {
      if (enabled === this.enabled) return;
      this.invalidate();
      this.enabled = enabled;
      if (enabled) this.synchronize();
    }

    selectBest(at) {
      // Keep each probe's original age: a slower warm reply cannot renew or
      // replace a better mapping, and an expired minimum cannot live forever.
      this.calibrations = this.calibrations.filter(sample => at >= sample.at
        && at - sample.at <= maxCaptureAgeMs);
      // Equal-quality replies prefer the new measured mapping, not an ageing
      // minimum. Slower replies still cannot replace or renew a better one.
      this.best = this.calibrations.reduce((best, sample) => !best || sample.rtt <= best.rtt ? sample : best, null);
      return this.best;
    }

    remember(samples) {
      this.calibrations = this.calibrations.concat(samples).slice(-limits.historySamples);
      this.selectBest(this.now());
    }

    scheduleWarm() {
      if (this.timer !== null) this.cancelTimer(this.timer);
      this.timer = null;
      if (this.destroyed || this.suspended || this.blocked || !this.enabled) return;
      // Hidden timers may run much later. Probe once when allowed; never catch
      // up with bursts or extend an old mapping's quality lifetime.
      const now = this.now(), fresh = this.selectBest(now), hidden = this.document?.hidden;
      const refresh = this.refreshNeeded || !fresh || now - fresh.at >= limits.refreshAgeMs;
      let delay = hidden ? limits.hiddenWarmMs : refresh ? limits.refreshMs : limits.keepWarmMs;
      if (!hidden && fresh) delay = Math.min(delay, Math.max(0, fresh.at + limits.refreshAgeMs - now));
      const due = Math.max(now + delay, this.lastAttempt + (hidden ? limits.hiddenWarmMs : limits.refreshMs), this.retryAt);
      const version = this.version;
      const timer = this.later(() => {
        if (version !== this.version || this.timer !== timer) return;
        this.timer = null;
        this.synchronize(true);
      }, Math.max(0, due - now));
      this.timer = timer;
    }

    capture(readPosition, options = {}) {
      const enabled = options.enabled === true;
      if (enabled !== this.enabled) { this.invalidate(); this.enabled = enabled; }
      if (options.request) this.request = options.request;
      let before, value, after;
      // A pause of the page between the two readings says nothing about the
      // position; reading it again does.
      for (let reads = 0; reads < 3; reads++) {
        before = this.now();
        value = readPosition();
        after = this.now();
        if (!(after - before > limits.maxSampleSpanMs)) break;
      }
      const at = (before + after) / 2;
      const span = after - before;
      if (!finite(before) || !finite(after) || span < 0 || (this.best && at < this.best.at)) this.invalidate();
      const best = this.selectBest(at);
      const age = best ? at - best.at : null;
      let status = "uncalibrated";
      if (!enabled) status = "disabled";
      else if (!finite(span) || span < 0 || span > limits.maxSampleSpanMs) status = "sampling_gap";
      else if (best && age >= 0 && age <= maxCaptureAgeMs) status = "calibrated";
      const timing = Object.freeze({ version: 1, status,
        sampled_host_mono_ms: status === "calibrated" ? at + best.offset : null,
        clock_epoch: status === "calibrated" ? best.epoch : null,
        rtt_ms: status === "calibrated" ? best.rtt : null,
        calibration_age_ms: status === "calibrated" ? age : null,
        sample_span_ms: finite(span) && span >= 0 ? span : null });
      if (enabled && !this.destroyed) {
        // Permission can turn off/on between two observations. A current
        // enabled snapshot may retry a forbidden probe after the fixed backoff.
        if (this.blocked && after - this.lastAttempt >= limits.refreshMs) this.blocked = false;
        this.synchronize();
      }
      return Object.freeze({ value, timing });
    }

    synchronize(warm = false) {
      if (this.inFlight) return this.inFlight;
      const started = this.now();
      const fresh = this.selectBest(started);
      const refresh = this.refreshNeeded || Boolean(fresh && started - fresh.at >= limits.refreshAgeMs);
      const interval = this.document?.hidden ? limits.hiddenWarmMs : fresh && !refresh ? limits.keepWarmMs : limits.refreshMs;
      if (this.destroyed || this.suspended || !this.enabled || this.blocked
        || typeof this.request !== "function" || !finite(started)) return Promise.resolve();
      if (started < this.retryAt || started - this.lastAttempt < interval) {
        if (this.timer === null) this.scheduleWarm();
        return Promise.resolve();
      }
      if (this.timer !== null) this.cancelTimer(this.timer);
      this.timer = null;
      this.lastAttempt = started;
      const version = this.version;
      const operation = (async () => {
        let epoch = null;
        const samples = this.document?.hidden || ((warm || fresh) && !refresh) ? 1 : limits.samples;
        for (let index = 0; index < samples; index++) {
          while (this.now() < this.nextProbeAt) {
            const wait = this.nextProbeAt - this.now();
            await new Promise(resolve => { this.pacing = {resolve, timer: this.later(resolve, wait)}; });
            this.pacing = null;
            if (version !== this.version || this.destroyed || !this.enabled) return;
          }
          if (version !== this.version || this.destroyed || !this.enabled) return;
          let expired = false;
          const timeout = this.later(() => { expired = true; }, limits.requestTimeoutMs);
          try {
            const t0 = this.now();
            this.nextProbeAt = t0 + limits.probeIntervalMs;
            const response = await this.request("/api/ear-monitor/clock", { cache: "no-store" });
            // Rate feedback outlives the round that sent the request. Focus or
            // permission toggles cannot erase a device-budget cooldown.
            if (response.status === 429) {
              this.retryAt = this.now() + this.backoffMs;
              this.backoffMs = Math.min(this.backoffMs * 2, limits.maxBackoffMs);
            }
            if (version !== this.version || this.destroyed) return;
            if (!response.ok) {
              if (response.status === 403 || response.status === 404) {
                this.blocked = true; this.best = null; this.calibrations = [];
              }
              throw new Error("clock_unavailable");
            }
            const envelope = await response.json();
            const t1 = this.now();
            if (version !== this.version || this.destroyed) return;
            if (expired || t1 - t0 > limits.requestTimeoutMs) { this.refreshNeeded = true; break; }
            const data = envelope?.ok === true ? envelope.data : null;
            if (!data || typeof data.clock_epoch !== "string" || !data.clock_epoch
              || data.clock_epoch.length > 128 || !finite(data.host_mono_ms) || data.host_mono_ms < 0
              || !finite(t0) || !finite(t1) || t1 < t0) throw new Error("invalid_clock");
            if (epoch !== null && epoch !== data.clock_epoch) { this.best = null; this.calibrations = []; }
            if (this.best && this.best.epoch !== data.clock_epoch) { this.best = null; this.calibrations = []; }
            epoch = data.clock_epoch;
            const rtt = t1 - t0;
            this.backoffMs = limits.refreshMs;
            if (rtt <= limits.maxRttMs) {
              this.refreshNeeded = false;
              this.remember([{ epoch, rtt, at: t1, offset: data.host_mono_ms - (t0 + t1) / 2 }]);
            } else this.refreshNeeded = true;
          } finally {
            this.cancelTimer(timeout);
          }
        }
      })().catch(() => {
        // A temporary slow/failed round need not discard a still-fresh mapping.
        // A 403/404 stops background probes; a later enabled capture can retry.
      }).finally(() => {
        this.inFlight = null;
        this.scheduleWarm();
        if (version !== this.version && !this.document?.hidden && this.enabled && !this.destroyed) this.synchronize();
      });
      this.inFlight = operation;
      return operation;
    }

    destroy() {
      this.destroyed = true;
      this.invalidate();
      this.document?.removeEventListener?.("visibilitychange", this.onVisibility);
      this.window?.removeEventListener?.("pageshow", this.onResume);
      this.window?.removeEventListener?.("pagehide", this.onPageHide);
      this.window?.removeEventListener?.("focus", this.onResume);
      this.permissionObserver?.disconnect();
    }
  }

  const clock = new HostClock();
  global.BilikaraHostObservationClock = Object.freeze({ limits, HostClock,
    capture: (readPosition, options) => clock.capture(readPosition, options) });
})(globalThis);
