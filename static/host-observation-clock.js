/* Host observation timing only; no playback controls or media ownership. */
(function (global) {
  "use strict";
  const limits = Object.freeze({ samples: 8, maxRttMs: 20, maxCalibrationAgeMs: 30000,
    maxSampleSpanMs: 5, refreshMs: 5000, activeLeaseMs: 10000, requestTimeoutMs: 1000 });
  const finite = value => typeof value === "number" && Number.isFinite(value);

  class HostClock {
    constructor(ctx = {}) {
      this.now = ctx.now || (() => global.performance.now());
      this.later = ctx.setTimeout || global.setTimeout.bind(global);
      this.cancelTimer = ctx.clearTimeout || global.clearTimeout.bind(global);
      this.Abort = ctx.AbortController || global.AbortController;
      this.document = ctx.document || global.document;
      this.window = ctx.window || global;
      this.request = ctx.request;
      this.enabled = false;
      this.best = null;
      this.version = 0;
      this.lastAttempt = -Infinity;
      this.activeUntil = -Infinity;
      this.timer = null;
      this.controller = null;
      this.inFlight = null;
      this.destroyed = false;
      this.blocked = false;
      this.onVisibility = () => {
        if (this.document?.hidden) return;
        this.invalidate();
        if (this.enabled) {
          this.activeUntil = this.now() + limits.activeLeaseMs;
          this.synchronize();
        }
      };
      this.onResume = () => this.onVisibility();
      this.document?.addEventListener?.("visibilitychange", this.onVisibility);
      this.window?.addEventListener?.("pageshow", this.onResume);
      this.window?.addEventListener?.("focus", this.onResume);
    }

    invalidate() {
      this.version++;
      this.best = null;
      this.lastAttempt = -Infinity;
      this.blocked = false;
      this.controller?.abort();
      this.controller = null;
      this.inFlight = null;
      if (this.timer !== null) this.cancelTimer(this.timer);
      this.timer = null;
    }

    capture(readPosition, options = {}) {
      const enabled = options.enabled === true;
      if (enabled !== this.enabled) { this.invalidate(); this.enabled = enabled; }
      if (options.request) this.request = options.request;
      const before = this.now();
      const value = readPosition();
      const after = this.now();
      const at = (before + after) / 2;
      const span = after - before;
      if (!finite(before) || !finite(after) || span < 0 || (this.best && at < this.best.at)) this.invalidate();
      const best = this.best;
      const age = best ? at - best.at : null;
      let status = "uncalibrated";
      if (!enabled) status = "disabled";
      else if (!finite(span) || span < 0 || span > limits.maxSampleSpanMs) status = "sampling_gap";
      else if (best && age >= 0 && age <= limits.maxCalibrationAgeMs) status = "calibrated";
      const timing = Object.freeze({ version: 1, status,
        sampled_host_mono_ms: status === "calibrated" ? at + best.offset : null,
        clock_epoch: status === "calibrated" ? best.epoch : null,
        rtt_ms: status === "calibrated" ? best.rtt : null,
        calibration_age_ms: status === "calibrated" ? age : null,
        sample_span_ms: finite(span) && span >= 0 ? span : null });
      if (enabled && !this.destroyed) {
        this.activeUntil = after + limits.activeLeaseMs;
        // Permission can turn off/on between two observations. A current
        // enabled snapshot may retry a forbidden probe after the fixed backoff.
        if (this.blocked && after - this.lastAttempt >= limits.refreshMs) this.blocked = false;
        this.synchronize();
      }
      return Object.freeze({ value, timing });
    }

    synchronize() {
      if (this.inFlight) return this.inFlight;
      const started = this.now();
      if (this.destroyed || !this.enabled || this.blocked
        || typeof this.request !== "function" || typeof this.Abort !== "function"
        || !finite(started) || started >= this.activeUntil || started - this.lastAttempt < limits.refreshMs) return Promise.resolve();
      if (this.timer !== null) this.cancelTimer(this.timer);
      this.timer = null;
      this.lastAttempt = started;
      const version = this.version;
      let best = null;
      const operation = (async () => {
        let epoch = null;
        for (let index = 0; index < limits.samples; index++) {
          const controller = new this.Abort();
          this.controller = controller;
          const timeout = this.later(() => controller.abort(), limits.requestTimeoutMs);
          try {
            const t0 = this.now();
            const response = await this.request("/api/ear-monitor/clock", { signal: controller.signal, cache: "no-store" });
            if (version !== this.version || this.destroyed) return;
            if (!response.ok) {
              if (response.status === 403 || response.status === 404) { this.blocked = true; this.best = null; }
              throw new Error("clock_unavailable");
            }
            const envelope = await response.json();
            const t1 = this.now();
            if (version !== this.version || this.destroyed) return;
            const data = envelope?.ok === true ? envelope.data : null;
            if (!data || typeof data.clock_epoch !== "string" || !data.clock_epoch
              || data.clock_epoch.length > 128 || !finite(data.host_mono_ms) || data.host_mono_ms < 0
              || !finite(t0) || !finite(t1) || t1 < t0) throw new Error("invalid_clock");
            if (epoch !== null && epoch !== data.clock_epoch) best = null;
            if (this.best && this.best.epoch !== data.clock_epoch) this.best = null;
            epoch = data.clock_epoch;
            const rtt = t1 - t0;
            if (rtt <= limits.maxRttMs && (!best || rtt < best.rtt)) {
              best = { epoch, rtt, at: t1, offset: data.host_mono_ms - (t0 + t1) / 2 };
            }
          } finally {
            this.cancelTimer(timeout);
            if (this.controller === controller) this.controller = null;
          }
        }
        if (version === this.version && best) this.best = best;
      })().catch(() => {
        if (version === this.version && !this.blocked && best) this.best = best;
        // A temporary slow/failed round need not discard a still-fresh mapping.
        // A 403/404 stops background probes; a later enabled capture can retry.
      }).finally(() => {
        if (version !== this.version) return;
        this.inFlight = null;
        if (!this.destroyed && !this.blocked && this.enabled
          && this.now() + limits.refreshMs < this.activeUntil) {
          this.timer = this.later(() => { this.timer = null; this.synchronize(); }, limits.refreshMs);
        }
      });
      this.inFlight = operation;
      return operation;
    }

    destroy() {
      this.destroyed = true;
      this.invalidate();
      this.document?.removeEventListener?.("visibilitychange", this.onVisibility);
      this.window?.removeEventListener?.("pageshow", this.onResume);
      this.window?.removeEventListener?.("focus", this.onResume);
    }
  }

  const clock = new HostClock();
  global.BilikaraHostObservationClock = Object.freeze({ limits, HostClock,
    capture: (readPosition, options) => clock.capture(readPosition, options) });
})(globalThis);
