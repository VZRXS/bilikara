/* LAN Remote ear monitor. Backend anchors are authoritative; this client only
 * estimates clock offset, projects those anchors and aligns its own audio.
 * Pure clock/projection/correction functions below have no DOM or I/O access.
 */
(function installRemoteEarMonitor(global) {
  "use strict";

  const limits = Object.freeze({
    defaultLeadMs: 200, minLeadMs: -5000, maxLeadMs: 5000,
    intentLimitMs: 3000, heartbeatWindowMs: 30000, driftThresholdMs: 15,
    rateThreshold: .020, seekThreshold: .080, startThreshold: .030,
    prepareIntervalMs: 2000, prepareLimitMs: 60000,
  });
  const finite = value => typeof value === "number" && Number.isFinite(value);
  const clamp = (value, minimum, maximum) => Math.min(maximum, Math.max(minimum, value));

  function preferences(value) {
    return {
      enabled: value?.enabled === true,
      leadMs: finite(value?.leadMs)
        ? clamp(Math.round(value.leadMs), limits.minLeadMs, limits.maxLeadMs) : limits.defaultLeadMs,
      selectedTrackId: typeof value?.selectedTrackId === "string" ? value.selectedTrackId : "",
    };
  }

  function clockSample(t0, t1, hostMonoMs) {
    if (![t0, t1, hostMonoMs].every(finite) || t1 < t0 || hostMonoMs < 0) return null;
    return { offset: hostMonoMs - (t0 + t1) / 2, rtt: t1 - t0, at: t1 };
  }

  class ClockEstimator {
    constructor() { this.reset(); }

    reset() {
      this.offset = null;
      this.rtt = null;
      this.heartbeats = [];
      this.heartbeatBaseline = null;
    }

    synchronize(samples) {
      const best = samples.filter(sample => sample && [sample.offset, sample.rtt, sample.at].every(finite)
        && sample.rtt >= 0).reduce((chosen, sample) => !chosen || sample.rtt < chosen.rtt ? sample : chosen, null);
      if (!best) return false;
      this.offset = best.offset;
      this.rtt = best.rtt;
      this.heartbeats = [];
      this.heartbeatBaseline = null;
      return true;
    }

    hostNow(localMs) {
      return finite(this.offset) && finite(localMs) ? localMs + this.offset : null;
    }

    heartbeat(hostMonoMs, arrivedAt) {
      if (![hostMonoMs, arrivedAt, this.offset].every(finite) || hostMonoMs < 0) return false;
      this.heartbeats = this.heartbeats.filter(sample => arrivedAt - sample.at <= limits.heartbeatWindowMs);
      this.heartbeats.push({ at: arrivedAt, difference: arrivedAt - hostMonoMs });
      const minimum = Math.min(...this.heartbeats.map(sample => sample.difference));
      if (this.heartbeatBaseline === null) this.heartbeatBaseline = minimum;
      // Arrival jitter can delay a heartbeat. The sliding minimum estimates the
      // stable one-way floor; only a changed floor requests another RTT round.
      return Math.abs(minimum - this.heartbeatBaseline) > limits.driftThresholdMs;
    }
  }

  function anchorFor(snapshot) {
    const status = snapshot?.player_status, anchor = status?.anchor;
    if (!snapshot?.current_item || !anchor
      || String(status.item_id) !== String(snapshot.current_item.id)
      || !Number.isSafeInteger(snapshot.playback_generation) || snapshot.playback_generation < 1
      || status.playback_generation !== snapshot.playback_generation
      || (anchor.item_id !== undefined && String(anchor.item_id) !== String(status.item_id))
      || (anchor.playback_generation !== undefined && anchor.playback_generation !== status.playback_generation)
      || ![anchor.host_mono_ms, anchor.audio_time, anchor.rate].every(finite)
      || anchor.host_mono_ms < 0 || anchor.audio_time < 0 || anchor.rate <= 0
      || typeof anchor.paused !== "boolean") return null;
    return anchor;
  }

  function projectAnchor(snapshot, hostMs, { leadMs = limits.defaultLeadMs, intentStartedHostMs = null } = {}) {
    const anchor = anchorFor(snapshot);
    if (!anchor || !finite(hostMs)) return null;
    if (anchor.source !== "web") return { status: "output_unavailable", playing: false, position: null };
    const tentative = anchor.paused && anchor.play_intent === true;
    const intentStart = finite(intentStartedHostMs) ? intentStartedHostMs : anchor.host_mono_ms;
    const intentEnd = intentStart + limits.intentLimitMs;
    const projectedAt = tentative ? Math.min(hostMs, intentEnd) : hostMs;
    const elapsed = anchor.paused && !tentative ? 0 : Math.max(0, projectedAt - anchor.host_mono_ms) / 1000;
    const effectiveDelay = snapshot.player_settings?.av_delay?.effective_delay_ms;
    // Rust already applied the AV policy. Translate only the difference since
    // the observation: Host audio = video - effective AV delay.
    const avTranslation = finite(effectiveDelay) && finite(anchor.av_delay_ms)
      ? (anchor.av_delay_ms - effectiveDelay) / 1000 : 0;
    return {
      position: Math.max(0, anchor.audio_time + elapsed * anchor.rate + avTranslation + preferences({ leadMs }).leadMs / 1000),
      playing: !anchor.paused || (tentative && hostMs < intentEnd),
      tentative, rate: anchor.rate, status: tentative ? "aligning" : "aligned",
    };
  }

  function correctionFor(actual, target, { starting = false, force = false } = {}) {
    if (![actual, target].every(finite)) return null;
    const error = actual - target;
    if (force || Math.abs(error) > (starting ? limits.startThreshold : limits.seekThreshold)) {
      return { action: "seek", time: Math.max(0, target), playbackRate: 1, error };
    }
    const playbackRate = !starting && Math.abs(error) >= limits.rateThreshold ? clamp(1 - error / 4, .98, 1.02) : 1;
    return { action: playbackRate === 1 ? "none" : "rate", playbackRate, error };
  }

  global.BilikaraEarMonitor = Object.freeze({ limits, preferences, clockSample, ClockEstimator, anchorFor, projectAnchor, correctionFor });
})(globalThis);
