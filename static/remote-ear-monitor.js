/* LAN Remote ear monitor. Backend anchors are authoritative; this client only
 * estimates clock offset, projects those anchors and aligns its own audio.
 * Pure clock/projection/correction functions below have no DOM or I/O access.
 */
(function installRemoteEarMonitor(global) {
  "use strict";

  const limits = Object.freeze({
    defaultLeadMs: 200, minLeadMs: -5000, maxLeadMs: 5000,
    intentLimitMs: 3000, discontinuityThreshold: .500, startThreshold: .015, clockEventRefreshMs: 60000,
    seekProbeMs: 16, seekProbeLimitMs: 2500, maxSeekDelayMs: 2000, seekSmoothing: .25,
    clockSamples: 8, clockMinSamples: 3, clockMaxRttMs: 30, clockSampleGapMs: 100,
    clockMinRoundMs: 2000, clockFollowupMs: 5000, clockRetryMs: 5000,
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

  function qualifiedClockSamples(samples) {
    const qualified = samples.filter(sample => sample && [sample.offset, sample.rtt, sample.at].every(finite)
      && sample.rtt >= 0 && sample.rtt <= limits.clockMaxRttMs);
    return qualified.length >= limits.clockMinSamples ? qualified : [];
  }

  class ClockEstimator {
    constructor() { this.reset(); }

    reset() {
      this.offset = null;
      this.rtt = null;
    }

    synchronize(samples) {
      const best = samples.filter(sample => sample && [sample.offset, sample.rtt, sample.at].every(finite)
        && sample.rtt >= 0).reduce((chosen, sample) => !chosen || sample.rtt < chosen.rtt ? sample : chosen, null);
      if (!best) return false;
      this.offset = best.offset;
      this.rtt = best.rtt;
      return true;
    }

    hostNow(localMs) {
      return finite(this.offset) && finite(localMs) ? localMs + this.offset : null;
    }

    // Compatibility with older callers. D3: heartbeat arrival jitter/drift
    // must never recalibrate the clock or disturb an already playing track.
    heartbeat() { return false; }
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

  function confirmedHostPause(snapshot, anchor) {
    return anchor?.paused === true && anchor.play_intent === false
      && ["paused", "ready-paused"].includes(snapshot?.player_status?.observed_phase);
  }

  function projectAnchor(snapshot, hostMs, { leadMs = limits.defaultLeadMs, intentStartedHostMs = null } = {}) {
    const anchor = anchorFor(snapshot);
    if (!anchor || !finite(hostMs)) return null;
    if (anchor.source !== "web") return { status: "output_unavailable", playing: false, position: null };
    // ready-paused is a loaded, held source, not permission to play early.
    // The explicit flag covers the countdown/fade; the phase also supports
    // older Hosts which have not yet added transition_hold to their anchors.
    const holding = anchor.paused && (anchor.transition_hold === true
      || (snapshot.player_status.observed_phase === "ready-paused" && anchor.play_intent === true));
    const tentative = !holding && anchor.paused && anchor.play_intent === true;
    const intentStart = finite(intentStartedHostMs) ? intentStartedHostMs : anchor.host_mono_ms;
    const intentEnd = intentStart + limits.intentLimitMs;
    const projectedAt = tentative ? Math.min(hostMs, intentEnd) : hostMs;
    // A confirmed Host pause is aligned even if the observation is old. Under
    // upstream U13 the Host may really play but report paused + false intent:
    // Remote then stays silent until observations recover; the root fix is upstream.
    const waitingForHost = holding || anchor.paused && !confirmedHostPause(snapshot, anchor)
      && (snapshot.player_status.observed_phase === "starting"
        || hostMs - anchor.host_mono_ms >= limits.intentLimitMs);
    const elapsed = anchor.paused && !tentative ? 0 : Math.max(0, projectedAt - anchor.host_mono_ms) / 1000;
    const effectiveDelay = snapshot.player_settings?.av_delay?.effective_delay_ms;
    // Rust already applied the AV policy. Translate only the difference since
    // the observation: Host audio = video - effective AV delay.
    const avTranslation = finite(effectiveDelay) && finite(anchor.av_delay_ms)
      ? (anchor.av_delay_ms - effectiveDelay) / 1000 : 0;
    return {
      position: Math.max(0, anchor.audio_time + elapsed * anchor.rate + avTranslation + preferences({ leadMs }).leadMs / 1000),
      playing: !anchor.paused || (tentative && hostMs < intentEnd),
      holding, tentative, rate: anchor.rate, status: tentative || waitingForHost ? "aligning" : "aligned",
    };
  }

  function correctionFor(actual, target, { starting = false, force = false } = {}) {
    if (![actual, target].every(finite)) return null;
    const error = actual - target;
    if (force || (starting ? Math.abs(error) > limits.startThreshold : Math.abs(error) >= limits.discontinuityThreshold)) {
      return { action: "seek", time: Math.max(0, target), playbackRate: 1, error };
    }
    return { action: "none", playbackRate: 1, error };
  }

  function seekResumeDelay(issuedAt, observedAt, requestedTime, actualTime, playing = true) {
    if (![issuedAt, observedAt, requestedTime, actualTime].every(finite)) return null;
    // Subtract media progress since the requested position, so a later frame
    // does not turn timer/event dispatch latency into decoder latency.
    const delay = observedAt - issuedAt - (playing ? (actualTime - requestedTime) * 1000 : 0);
    return delay >= -1 && delay <= limits.maxSeekDelayMs ? Math.max(0, delay) : null;
  }

  function smoothSeekDelay(previous, measured) {
    return !finite(measured) ? previous : !finite(previous) ? measured
      : previous + limits.seekSmoothing * (measured - previous);
  }

  function alignmentEvent(previous, snapshot) {
    const anchor = anchorFor(snapshot), before = anchorFor(previous);
    if (!anchor) return null;
    if (!before || snapshot.state_epoch !== previous.state_epoch
      || snapshot.playback_generation !== previous.playback_generation
      || snapshot.current_item.id !== previous.current_item.id) return "program";
    if (["paused", "play_intent", "source", "rate", "transition_hold"].some(key => anchor[key] !== before[key])
      || snapshot.player_status.observed_phase !== previous.player_status.observed_phase) return "playback";
    if (snapshot.player_settings?.av_delay?.effective_delay_ms !== previous.player_settings?.av_delay?.effective_delay_ms) return "av_delay";
    // Ordinary progress observations carry fresh timestamps too. They are not
    // seek events. This wire format has no seek token: only an unmistakable
    // >=500ms discontinuity in the Host trajectory is treated as a jump.
    const projected = projectAnchor(previous, anchor.host_mono_ms, { leadMs: 0 });
    return anchor.host_mono_ms >= before.host_mono_ms && finite(projected?.position)
      && Math.abs(anchor.audio_time - projected.position) >= limits.discontinuityThreshold ? "host_jump" : null;
  }

  // A short silent WAV unlocks the one media element in the activation stack,
  // before any clock/catalog request. It never becomes a second playback node.
  const silence = new Uint8Array([
    82, 73, 70, 70, 38, 0, 0, 0, 87, 65, 86, 69,
    102, 109, 116, 32, 16, 0, 0, 0, 1, 0, 1, 0,
    64, 31, 0, 0, 64, 31, 0, 0, 1, 0, 8, 0,
    100, 97, 116, 97, 2, 0, 0, 0, 128, 128,
  ]);
  const instances = new WeakMap();

  function mediaUrl(value) {
    // URLs are issued by the Host; never derive file paths from snapshot IDs.
    if (typeof value !== "string" || !value.startsWith("/api/ear-monitor/") || value.includes("\\")) return "";
    const url = new URL(value, "http://ear-monitor.invalid");
    return url.origin === "http://ear-monitor.invalid" && url.pathname.startsWith("/api/ear-monitor/") ? value : "";
  }

  class Monitor {
    constructor(root, ctx) {
      this.root = root;
      this.ctx = ctx;
      this.now = ctx.clock?.now || (() => global.performance.now());
      this.later = ctx.clock?.setTimeout || global.setTimeout.bind(global);
      this.cancelTimer = ctx.clock?.clearTimeout || global.clearTimeout.bind(global);
      this.fetch = ctx.fetch || global.fetch.bind(global);
      this.storageKey = `bilikara.ear-monitor.v1.${encodeURIComponent(ctx.deviceId || "local")}`;
      try { this.storage = ctx.storage || global.localStorage; } catch { this.storage = null; }
      let saved;
      try { saved = JSON.parse(this.storage?.getItem(this.storageKey) || "null"); } catch { /* Unavailable or malformed local settings. */ }
      this.settings = preferences(saved);
      this.enabled = this.settings.enabled;
      this.status = this.enabled ? "resume_required" : "off";
      this.connected = true;
      this.unlocked = false;
      this.resumeRequired = this.enabled;
      this.destroyed = false;
      this.audio = null;
      this.estimator = new ClockEstimator();
      this.requests = new Set();
      this.listeners = [];
      this.tracks = [];
      this.selectedId = "";
      this.failed = new Set();
      this.staleUrls = new Set();
      this.warmedUrls = new Set();
      this.activeUrl = "";
      this.activeTrackKey = "";
      this.catalogVersion = 0;
      this.activationVersion = 0;
      this.startVersion = 0;
      this.startDelayMs = 0;
      this.seekDelayMs = null;
      this.positionSequence = 0;
      this.intentStartedHostMs = null;
      this.alignmentPending = null;
      this.recoveryArmed = true;
      this.diagnostics = { largeRealignments: 0, lastLargeRealignment: null,
        positioningCorrections: 0, lastStartErrorMs: null, seekDelayEstimateMs: null, events: [] };
      this.lastSyncAt = -Infinity;
      this.activeClock = this.pendingClock = null;
      this.clockApplications = 0;
      this.clockForStart = false;
      this.update(ctx.getSnapshot?.());
      this.publish();
    }

    available() {
      return this.ctx.transportMode !== "internet" && global.BilikaraRemoteTransport?.mode !== "internet"
        && this.snapshot?.capabilities?.ear_monitor === true && this.snapshot?.player_settings?.ear_monitor_enabled !== false;
    }

    persist() {
      this.settings.enabled = this.enabled;
      try { this.storage?.setItem(this.storageKey, JSON.stringify(this.settings)); } catch { /* Audio still works without storage. */ }
    }

    getState() {
      return {
        enabled: this.enabled, leadMs: this.settings.leadMs, selectedTrackId: this.selectedId,
        tracks: this.tracks.map(track => ({
          id: track.id, label: track.label, state: track.state,
          // R2 uses delivery for its notice. Report the Remote's active source,
          // even while the Host still describes the transcode job as preparing.
          delivery: this.selectedId === track.id && this.activeUrl === this.fallback?.url
            && this.fallback.key === this.selectionKey(track) ? "original_fallback" : track.delivery,
        })),
        status: this.status, keyShift: finite(this.snapshot?.player_settings?.key_shift) ? this.snapshot.player_settings.key_shift : 0,
        diagnostics: { ...this.diagnostics, positioningPending: Boolean(this.positioning),
          clock: { active: this.activeClock && { ...this.activeClock }, pending: this.pendingClock && { ...this.pendingClock.quality },
            sampling: Boolean(this.syncing), applications: this.clockApplications },
          events: this.diagnostics.events.map(event => ({ ...event })) },
      };
    }

    publish() {
      const model = this.getState(), signature = JSON.stringify(model);
      if (signature === this.published) return;
      this.published = signature;
      if (this.root.dataset) this.root.dataset.earMonitorDiagnostics = JSON.stringify(model.diagnostics);
      this.ctx.onChange?.(model);
    }

    setStatus(status) { this.status = status; this.publish(); }

    listen(target, type, callback) {
      target?.addEventListener(type, callback);
      this.listeners.push(() => target?.removeEventListener(type, callback));
    }

    bindStream() {
      const source = this.ctx.getEventSource?.();
      if (source === this.eventSource) return;
      this.unbindStream?.();
      this.eventSource = source;
      if (!source) return;
      const disconnected = () => { if (this.eventSource === source) this.setConnected(false); };
      source.addEventListener("error", disconnected);
      this.unbindStream = () => {
        source.removeEventListener("error", disconnected);
      };
    }

    ensureAudio() {
      if (this.audio) return;
      this.audio = this.ctx.audio || (this.root.ownerDocument || global.document).createElement("audio");
      this.audio.preload = "auto";
      this.audio.playsInline = true;
      this.audio.preservesPitch = true;
      this.audio.muted = true;
      this.listen(this.audio, "loadedmetadata", () => this.reconcile());
      this.listen(this.audio, "playing", () => this.playing());
      this.listen(this.audio, "seeked", () => {
        this.alignmentSeeking = false;
        this.seekLanded();
      });
      this.listen(this.audio, "timeupdate", () => this.probePositioning());
      this.listen(this.audio, "error", () => { void this.mediaError(); });
      this.listen(this.audio, "pause", () => {
        // A browser interruption is not a Host pause. It needs another gesture.
        // A queued event from a previous source cannot override current media
        // state. Owned pauses are muted before pause(), without a sticky flag.
        if (this.audio.paused && !this.audio.muted && this.mayPlay() && !this.starting && !this.audio.ended) {
          this.resumeRequired = true;
          this.unlocked = false;
          this.setStatus("resume_required");
        }
      });
      const document = this.root.ownerDocument || global.document;
      this.listen(document, "visibilitychange", () => {
        if (document.hidden) {
          this.clockRoundVersion = (this.clockRoundVersion || 0) + 1;
          this.clearClockTimers(); this.pendingClock = null;
          this.abortRequests("clock"); this.syncing = null;
        }
        if (!document.hidden && this.enabled) {
          void this.synchronize({ silent: true, reason: "foreground" });
          this.scheduleClockFollowup();
          this.update(this.ctx.getSnapshot?.() || this.snapshot);
          this.reconcile();
        }
      });
    }

    abortRequests(kind = null) {
      for (const request of this.requests) if (!kind || request.kind === kind) request.abort();
    }

    stopAudio(clear = false) {
      this.cancelPositioning();
      this.startVersion++;
      this.starting = null;
      if (!this.audio) return;
      // Mute first so an owned pause cannot be mistaken for an interruption.
      this.audio.muted = true;
      this.audio.pause();
      this.audio.playbackRate = 1;
      if (clear) {
        this.activeUrl = this.activeTrackKey = "";
        this.audio.removeAttribute("src");
        this.audio.load();
        this.releaseUnlockSource();
      }
    }

    unlockSource() {
      // Create synchronously in the gesture, and reuse it if permission fails.
      // The native Host admits blob media; its CSP does not admit inline media.
      if (!this.unlockUrl) this.unlockUrl = global.URL.createObjectURL(new global.Blob([silence], { type: "audio/wav" }));
      return this.unlockUrl;
    }

    releaseUnlockSource() {
      if (!this.unlockUrl) return;
      const url = this.unlockUrl;
      this.unlockUrl = null;
      if (this.audio?.src === url) {
        this.audio.removeAttribute("src");
        this.audio.load();
      }
      global.URL.revokeObjectURL(url);
    }

    schedule() {
      if (this.timer || !this.enabled || this.destroyed) return;
      this.timer = this.later(() => {
        this.timer = null;
        if (!this.enabled || this.destroyed) return;
        this.update(this.ctx.getSnapshot?.() || this.snapshot);
        if (this.connected && this.available() && this.unlocked && this.estimator.offset === null) void this.synchronize();
        this.reconcile();
        this.schedule();
      }, (this.root.ownerDocument || global.document)?.hidden ? 15000 : 1000);
    }

    async request(url, kind, read, options = {}) {
      const request = new global.AbortController();
      request.kind = kind;
      this.requests.add(request);
      const deadline = this.later(() => request.abort(), 8000);
      try {
        const response = await this.fetch(url, { credentials: "same-origin", cache: "no-store", ...options, signal: request.signal });
        return await read(response);
      } finally {
        this.cancelTimer(deadline);
        this.requests.delete(request);
      }
    }

    requestJson(url, kind) {
      return this.request(url, kind, async response => {
        const payload = await response.json();
        if (!response.ok || payload?.ok === false) {
          const error = new Error(payload?.code || payload?.error?.code || "ear_monitor_unavailable");
          error.status = response.status;
          throw error;
        }
        return payload.data ?? payload;
      });
    }

    pauseClock(ms) {
      if (this.ctx.clock?.sleep) return this.ctx.clock.sleep(ms);
      return new Promise(resolve => {
        const timer = this.later(() => { this.clockWait = null; resolve(); }, ms);
        this.clockWait = { timer, resolve };
      });
    }

    clearClockTimers() {
      this.cancelTimer(this.clockFollowupTimer); this.cancelTimer(this.clockRetryTimer);
      this.clockFollowupTimer = this.clockRetryTimer = null;
      if (this.clockWait) {
        this.cancelTimer(this.clockWait.timer);
        const resolve = this.clockWait.resolve; this.clockWait = null; resolve();
      }
    }

    scheduleClockFollowup() {
      this.cancelTimer(this.clockFollowupTimer);
      if (!this.enabled || this.destroyed) return;
      this.clockFollowupTimer = this.later(() => {
        this.clockFollowupTimer = null;
        if (!(this.root.ownerDocument || global.document)?.hidden) void this.synchronize({ silent: true, reason: "wake_followup" });
      }, limits.clockFollowupMs);
    }

    applyPendingClock() {
      const pending = this.pendingClock;
      if (!pending || this.now() - pending.quality.sampledAt >= limits.clockEventRefreshMs) return false;
      if (!this.estimator.synchronize(pending.samples)) return false;
      this.activeClock = { ...pending.quality, appliedAt: this.now(), ageAtApplyMs: this.now() - pending.quality.sampledAt };
      this.pendingClock = null; this.clockError = null; this.clockForStart = false;
      this.clockApplications++;
      return true;
    }

    synchronize({ silent = false, reason = "connect" } = {}) {
      if (this.syncing) return this.syncing;
      if (!this.enabled || !this.available() || !this.connected || this.destroyed
        || (this.root.ownerDocument || global.document)?.hidden) return Promise.resolve();
      const wait = Math.max((this.clockRetryAt || 0) - this.now(), limits.clockMinRoundMs - (this.now() - this.lastSyncAt));
      if (wait > 0) {
        // A toggle or focus change must retain the request budget without
        // losing the retry when its previous lifecycle timer was cancelled.
        if (!this.clockRetryTimer) this.clockRetryTimer = this.later(() => {
          this.clockRetryTimer = null; void this.synchronize({ silent, reason });
        }, wait);
        return Promise.resolve();
      }
      this.lastSyncAt = this.now();
      this.diagnostics.lastClockAttempt = { at: this.now(), reason, result: "sampling", samples: 0 };
      const version = this.activationVersion, round = this.clockRoundVersion || 0;
      const current = () => version === this.activationVersion && round === (this.clockRoundVersion || 0)
        && this.enabled && this.available() && this.connected && !this.destroyed;
      const operation = (async () => {
        const samples = [];
        // Always discard one radio/decoder wake-up exchange, even if it looks fast.
        const warmup = await this.requestJson("/api/ear-monitor/clock", "clock");
        for (let i = 0; i < limits.clockSamples; i++) {
          await this.pauseClock(limits.clockSampleGapMs);
          if (!current()) return;
          const t0 = this.now();
          const data = await this.requestJson("/api/ear-monitor/clock", "clock");
          if (!current()) return;
          if (warmup.clock_epoch && data.clock_epoch !== warmup.clock_epoch) throw new Error("clock_epoch_changed");
          samples.push(clockSample(t0, this.now(), data.host_mono_ms));
        }
        const qualified = qualifiedClockSamples(samples);
        this.diagnostics.lastClockAttempt = { at: this.now(), reason, samples: samples.length,
          acceptedSamples: samples.filter(sample => sample && sample.rtt <= limits.clockMaxRttMs).length,
          bestRttMs: samples.some(Boolean) ? Math.min(...samples.filter(Boolean).map(sample => sample.rtt)) : null,
          maxRttMs: limits.clockMaxRttMs,
          warmupDiscarded: true };
        if (!qualified.length) throw new Error("unqualified_clock");
        const best = qualified.reduce((a, b) => a.rtt <= b.rtt ? a : b);
        this.pendingClock = { samples: qualified, quality: { offsetMs: best.offset, rttMs: best.rtt,
          samples: qualified.length, totalSamples: samples.length, sampledAt: this.now(), reason, warmupDiscarded: true } };
        this.clockRetryAt = 0; this.clockRetries = 0;
        this.diagnostics.lastClockAttempt = { ...this.diagnostics.lastClockAttempt, result: "qualified", rttMs: best.rtt };
        if (this.estimator.offset === null || this.clockForStart || !silent) this.applyPendingClock();
        this.scheduleIntentLimit();
        this.reconcile();
      })().catch(error => {
        if (!current()) return;
        this.diagnostics.lastClockAttempt = { ...this.diagnostics.lastClockAttempt, at: this.now(), reason, result: error.message };
        if (error.status === 403 || this.estimator.offset === null || this.clockForStart) {
          this.stopAudio();
          this.clockError = error.status === 403 ? "unavailable" : "aligning";
          this.setStatus(this.clockError);
        }
        if (error.status !== 403) {
          const wait = Math.min(60000, limits.clockRetryMs * 2 ** Math.min(this.clockRetries || 0, 4));
          this.clockRetries = (this.clockRetries || 0) + 1;
          this.clockRetryAt = this.now() + wait;
          this.cancelTimer(this.clockRetryTimer);
          this.clockRetryTimer = this.later(() => {
            this.clockRetryTimer = null;
            void this.synchronize({ silent, reason });
          }, wait);
        }
      }).finally(() => {
        if (this.syncing === operation) { this.syncing = null; this.publish(); }
      });
      this.syncing = operation;
      return operation;
    }

    heartbeat() { /* Kept for mount callers; never drives playback or clock requests. */ }

    scheduleIntentLimit() {
      this.cancelTimer(this.intentTimer);
      this.intentTimer = null;
      const hostNow = this.estimator.hostNow(this.now());
      const anchor = anchorFor(this.snapshot);
      const start = this.intentStartedHostMs ?? (anchor?.paused && !confirmedHostPause(this.snapshot, anchor) ? anchor.host_mono_ms : null);
      if (this.enabled && finite(start) && finite(hostNow) && hostNow < start + limits.intentLimitMs) {
        this.intentTimer = this.later(() => { this.intentTimer = null; this.reconcile(); },
          start + limits.intentLimitMs - hostNow);
      }
    }

    update(snapshot) {
      if (this.destroyed || !snapshot) return;
      if (this.snapshot?.state_epoch === snapshot.state_epoch
        && finite(snapshot.state_revision) && snapshot.state_revision < this.snapshot.state_revision) return;
      this.bindStream();
      const event = alignmentEvent(this.snapshot, snapshot);
      if (event) this.alignmentPending = event;
      const programKey = JSON.stringify([snapshot.state_epoch, snapshot.playback_generation, snapshot.current_item?.id]);
      const catalogKey = JSON.stringify([programKey, snapshot.current_item?.artifact_set_id, snapshot.current_item?.cache_status,
        snapshot.playlist?.[0]?.id, snapshot.playlist?.[0]?.artifact_set_id, snapshot.playlist?.[0]?.cache_status]);
      if (snapshot.state_epoch !== this.snapshot?.state_epoch) {
        this.clearClockTimers(); this.activeClock = this.pendingClock = null;
        this.clockRetryAt = 0;
        this.estimator.reset();
        this.lastSyncAt = -Infinity;
        this.activationVersion++;
        this.abortRequests("clock");
        this.syncing = null;
      }
      const wasAvailable = this.available();
      this.snapshot = snapshot;
      if (wasAvailable && !this.available()) {
        this.clearClockTimers(); this.pendingClock = null;
        // A clock 403 can arrive just ahead of the permission snapshot. The
        // next allowed lifecycle must not inherit that terminal clock error.
        this.estimator.reset(); this.activeClock = null;
        this.clockError = null; this.clockForStart = false;
        this.activationVersion++;
        this.catalogVersion++;
        this.abortRequests();
        this.activating = this.syncing = this.loading = null;
        this.loadedCatalog = null;
        this.clearTrackTimers();
        this.preparation = this.nextPreparation = null;
        this.stopAudio(true);
      }
      if (programKey !== this.programKey) {
        this.diagnostics.programTransitions = (this.diagnostics.programTransitions || 0) + 1;
        this.recoveryArmed = true;
        this.intentStartedHostMs = null;
        this.clearTrackTimers();
        this.preparation = this.nextPreparation = this.fallback = null;
        this.sourceTracks = [];
        this.tracks = [];
        this.selectedId = "";
        this.failed.clear();
        this.staleUrls.clear();
        this.abortRequests("prefetch");
        this.stopAudio(true);
        this.programKey = programKey;
      }
      if (catalogKey !== this.catalogKey) {
        this.catalogVersion++;
        this.abortRequests("tracks");
        this.loading = null;
        this.loadedCatalog = null;
        this.catalogKey = catalogKey;
        this.tracksRetryAt = 0;
        this.trackError = null;
      }
      const anchor = anchorFor(snapshot);
      if (anchor?.paused && anchor.play_intent === true) this.intentStartedHostMs ??= anchor.host_mono_ms;
      else this.intentStartedHostMs = null;
      this.scheduleIntentLimit();
      if (this.enabled && this.available() && this.connected && this.unlocked) {
        if (this.estimator.offset === null) void this.synchronize();
        if (this.loadedCatalog !== this.catalogKey) void this.refreshTracks();
      }
      this.reconcile();
      this.schedule();
    }

    refreshTracks() {
      if (this.loading) return this.loading;
      if (!this.enabled || !this.connected || !this.available() || !this.unlocked
        || this.now() < (this.tracksRetryAt || 0)
        || ((this.preparation || this.nextPreparation) && this.now() - this.lastTracksAt < limits.prepareIntervalMs)
        || !this.snapshot?.current_item || this.snapshot.current_item.cache_status !== "ready") return Promise.resolve();
      const version = this.catalogVersion;
      this.lastTracksAt = this.now();
      const query = new URLSearchParams({ item_id: String(this.snapshot.current_item.id) });
      if (this.settings.selectedTrackId) query.set("want", this.settings.selectedTrackId);
      const operation = this.requestJson(`/api/ear-monitor/tracks?${query}`, "tracks").then(data => {
        if (version !== this.catalogVersion || !this.enabled || this.destroyed) return;
        const item = data.items?.find(entry => entry.role === "current" && String(entry.item_id) === String(this.snapshot.current_item.id)
          && entry.artifact_set_id === this.snapshot.current_item.artifact_set_id);
        this.sourceTracks = (item?.tracks || []).filter(track => typeof track.id === "string").map(track => ({ ...track,
          url: mediaUrl(track.url), original_url: mediaUrl(track.original_url),
        }));
        this.tracks = this.sourceTracks.map(track => this.fallback?.key === this.selectionKey(track)
          ? { ...track, url: this.fallback.url, state: "ready", delivery: "original_fallback" } : track);
        this.hostSelectedId = item?.host_selected_variant_id;
        this.trackError = null;
        this.loadedCatalog = this.catalogKey;
        this.prefetchNext(data.items || []);
        this.chooseTrack();
      }).catch(error => {
        if (version !== this.catalogVersion || !this.enabled || this.destroyed) return;
        this.stopAudio();
        this.trackError = error.status === 403 ? "unavailable" : "disconnected";
        this.loadedCatalog = null;
        this.tracksRetryAt = this.now() + 5000;
        this.setStatus(this.trackError);
      }).finally(() => { if (this.loading === operation) this.loading = null; });
      this.loading = operation;
      return operation;
    }

    trackKey(track) { return JSON.stringify([this.programKey, this.snapshot?.current_item?.artifact_set_id, track?.id, track?.delivery]); }
    selectionKey(track) { return JSON.stringify([this.programKey, this.snapshot?.current_item?.artifact_set_id, track?.id]); }

    typeSupported(track) {
      const type = track.mime ? `${track.mime}${track.codec ? `; codecs="${track.codec}"` : ""}` : "";
      return !type || this.audio.canPlayType(type) !== "";
    }

    supported(track) {
      if (this.failed.has(this.trackKey(track))) return false;
      if (track.state === "preparing") return true;
      if (!track.url || (track.state !== "ready" && track.delivery !== "original_fallback")) return false;
      return this.typeSupported(track);
    }

    chooseTrack() {
      if (!this.enabled || !this.connected || !this.available() || !this.unlocked || this.destroyed) { this.reconcile(); return; }
      const candidates = this.tracks.filter(track => this.supported(track));
      const track = [this.selectedId, this.settings.selectedTrackId, this.hostSelectedId]
        .map(id => candidates.find(candidate => candidate.id === id)).find(Boolean) || candidates[0];
      this.selectedId = track?.id || "";
      if (!track) { this.cancelPreparation(); this.stopAudio(true); this.setStatus("no_tracks"); return; }
      if (track.state === "preparing") { this.waitForTrack(track); return; }
      this.cancelPreparation();
      const key = this.trackKey(track);
      if (this.activeUrl !== track.url || this.activeTrackKey !== key) {
        this.stopAudio();
        this.activeUrl = track.url;
        this.activeTrackKey = key;
        this.audio.src = track.url;
        this.releaseUnlockSource();
        this.audio.load();
      }
      this.reconcile();
    }

    clearTrackTimers() {
      this.cancelTimer(this.preparationTimer);
      this.cancelTimer(this.nextPreparationTimer);
      this.preparationTimer = this.nextPreparationTimer = null;
    }

    cancelPreparation() {
      this.cancelTimer(this.preparationTimer);
      this.preparationTimer = null;
      this.preparation = null;
    }

    waitForTrack(track) {
      if (!this.enabled || !this.connected || !this.available() || this.destroyed) return;
      const key = this.selectionKey(track);
      if (this.preparation?.key !== key) this.preparation = { key, since: this.now() };
      this.stopAudio(true);
      this.setStatus("preparing");
      this.cancelTimer(this.preparationTimer);
      const remaining = this.preparation.since + limits.prepareLimitMs - this.now();
      if (remaining <= 0) {
        if (track.original_url) {
          this.fallback = { key, url: track.original_url };
          this.tracks = this.tracks.map(entry => entry.id === track.id
            ? { ...entry, url: track.original_url, state: "ready", delivery: "original_fallback" } : entry);
          this.cancelPreparation();
          this.chooseTrack();
        } else {
          this.failed.add(this.trackKey(track));
          this.cancelPreparation();
          this.chooseTrack();
        }
        return;
      }
      const interval = Math.max(limits.prepareIntervalMs, finite(track.retry_after_ms) ? track.retry_after_ms : 0);
      this.preparationTimer = this.later(() => {
        this.preparationTimer = null;
        if (!this.enabled || !this.connected || this.destroyed) return;
        if (this.now() - this.preparation.since >= limits.prepareLimitMs) this.waitForTrack(track);
        else void this.refreshTracks().finally(() => {
          if (this.preparation?.key === key && !this.preparationTimer && this.enabled && this.connected && this.available() && !this.destroyed) this.waitForTrack(track);
        });
      }, Math.min(remaining, Math.max(0, this.lastTracksAt + interval - this.now())));
    }

    prefetchNext(items) {
      this.cancelTimer(this.nextPreparationTimer);
      this.nextPreparationTimer = null;
      const head = this.snapshot?.playlist?.[0];
      const item = items.find(entry => entry.role === "next" && String(entry.item_id) === String(head?.id)
        && entry.artifact_set_id === head?.artifact_set_id && head?.cache_status === "ready");
      const candidates = (item?.tracks || []).filter(track => track.state === "preparing"
        || ((track.state === "ready" || track.delivery === "original_fallback") && this.typeSupported(track)));
      const track = candidates.find(entry => entry.id === this.settings.selectedTrackId)
        || candidates.find(entry => entry.id === item?.host_selected_variant_id) || candidates[0];
      if (!track) { this.nextPreparation = null; this.abortRequests("prefetch"); return; }
      const key = JSON.stringify([item.item_id, item.artifact_set_id, track.id]);
      if (track.state === "preparing") {
        if (this.nextPreparation?.key !== key) this.nextPreparation = { key, since: this.now() };
        const remaining = this.nextPreparation.since + limits.prepareLimitMs - this.now();
        if (remaining > 0) {
          const interval = Math.max(limits.prepareIntervalMs, finite(track.retry_after_ms) ? track.retry_after_ms : 0);
          this.nextPreparationTimer = this.later(() => {
            this.nextPreparationTimer = null;
            if (this.enabled && this.connected && !this.destroyed) void this.refreshTracks();
          }, Math.min(remaining, Math.max(0, this.lastTracksAt + interval - this.now())));
        }
        return;
      }
      this.nextPreparation = null;
      const url = mediaUrl(track.url);
      if (!url || this.warmedUrls.has(url)) return;
      this.abortRequests("prefetch");
      this.warmedUrls.add(url);
      if (this.warmedUrls.size > 4) this.warmedUrls.delete(this.warmedUrls.values().next().value);
      // Warm a bounded prefix. A server ignoring Range must not turn prefetch
      // into a full-file allocation, and this optimization never creates audio.
      void this.request(url, "prefetch", async response => {
        if (!response.ok) { await response.body?.cancel(); return; }
        const reader = response.body?.getReader();
        if (!reader) return;
        try {
          let received = 0;
          while (received < 65536) {
            const { done, value } = await reader.read();
            if (done) break;
            received += value.byteLength;
          }
        } finally { await reader.cancel(); }
      }, { cache: "default", headers: { Range: "bytes=0-65535" } }).catch(() => { /* Prefetch never interrupts the current song. */ });
    }

    target() {
      return projectAnchor(this.snapshot, this.estimator.hostNow(this.now()), {
        leadMs: this.settings.leadMs, intentStartedHostMs: this.intentStartedHostMs,
      });
    }

    mayPlay() {
      return this.enabled && !this.destroyed && this.connected && this.available() && this.unlocked
        && Boolean(this.activeUrl) && this.target()?.playing === true;
    }

    seek(position) {
      const duration = this.audio.duration;
      const target = Math.max(0, finite(duration) ? Math.min(position, duration) : position);
      try {
        this.audio.currentTime = target;
        this.lastSeekTarget = target;
        this.alignmentSeeking = this.audio.seeking;
        return true;
      } catch { return false; }
    }

    cancelPositioning() {
      this.cancelTimer(this.positionProbeTimer);
      this.positionProbeTimer = null;
      this.positioning = null;
      this.alignmentSeeking = false;
    }

    positionEvent(reason, target, start = false) {
      this.cancelPositioning();
      const event = { id: ++this.positionSequence, reason, at: this.now(), version: ++this.startVersion,
        mode: target.playing ? start ? "start" : "playing" : "paused", corrected: false,
        primaryErrorMs: null, finalErrorMs: null, seekDelayMs: null,
        clock: this.activeClock && { rttMs: this.activeClock.rttMs, samples: this.activeClock.samples,
          sampledAt: this.activeClock.sampledAt, ageMs: this.now() - this.activeClock.sampledAt } };
      this.positioning = event;
      this.alignmentPending = null;
      this.audio.muted = true;
      this.audio.playbackRate = 1;
      this.setStatus("aligning");
      this.issuePositioningSeek(event, target.position + (target.playing
        ? ((this.seekDelayMs || 0) + (start ? this.startDelayMs : 0)) / 1000 : 0));
    }

    issuePositioningSeek(event, position) {
      if (this.positioning !== event) return;
      event.issuedAt = this.now(); event.landedAt = null; event.probeTime = null;
      if (!this.seek(position)) { this.finishPositioning(event, "seek_failed"); return; }
      event.seekTarget = this.lastSeekTarget;
      if (!this.audio.seeking) this.seekLanded();
      this.schedulePositionProbe();
    }

    seekLanded() {
      const event = this.positioning;
      if (!event || this.audio.seeking || event.landedAt !== null) return;
      event.landedAt = this.now(); event.probeTime = this.audio.currentTime;
      if (event.mode === "paused") { this.measurePositioning(event); return; }
      if (event.mode === "start" && !event.corrected) event.primarySeekMs = event.landedAt - event.issuedAt;
      if (this.audio.paused || (event.mode === "start" && event.playAt === undefined)) {
        event.playAt = this.now();
        this.starting = { at: event.playAt, version: event.version };
        let playing;
        try { playing = this.audio.play(); } catch (error) { playing = Promise.reject(error); }
        Promise.resolve(playing).catch(error => {
          if (this.positioning !== event || event.version !== this.startVersion) return;
          if (error.name === "NotAllowedError") {
            this.stopAudio(); this.unlocked = false; this.resumeRequired = true; this.setStatus("resume_required");
          } else if (error.name !== "AbortError") void this.mediaError();
        });
      }
      this.schedulePositionProbe();
    }

    schedulePositionProbe() {
      const event = this.positioning;
      if (!event || this.positionProbeTimer || this.now() - event.issuedAt >= limits.seekProbeLimitMs) return;
      this.positionProbeTimer = this.later(() => {
        this.positionProbeTimer = null;
        this.probePositioning();
        this.schedulePositionProbe();
      }, limits.seekProbeMs);
    }

    probePositioning(playing = false) {
      const event = this.positioning;
      if (!event || this.destroyed || this.audio.seeking) return;
      if (event.landedAt === null) { this.seekLanded(); return; }
      if (event.mode === "paused") { this.measurePositioning(event); return; }
      if (!this.audio.paused && (playing || this.audio.currentTime > event.probeTime + .0001)) this.measurePositioning(event);
    }

    measurePositioning(event) {
      if (this.positioning !== event) return;
      const target = this.target();
      if (!target || (event.mode !== "paused" && !target.playing)) return;
      const actual = this.audio.currentTime, error = (actual - target.position) * 1000;
      const measured = event.mode === "start" && !event.corrected ? event.primarySeekMs
        : seekResumeDelay(event.issuedAt, this.now(), event.seekTarget, actual, event.mode !== "paused");
      if (finite(measured)) {
        event.seekDelayMs = measured;
        this.seekDelayMs = smoothSeekDelay(this.seekDelayMs, measured);
        this.diagnostics.seekDelayEstimateMs = this.seekDelayMs;
      }
      if (!event.corrected) {
        event.primaryErrorMs = error;
        if (event.mode === "start") {
          this.startDelayMs = clamp(this.now() - event.playAt - (actual - event.seekTarget) * 1000, 0, 1000);
          this.diagnostics.lastStartErrorMs = error;
        }
        if (Math.abs(error) > limits.startThreshold * 1000) {
          event.corrected = true;
          this.starting = null;
          this.diagnostics.positioningCorrections++;
          this.issuePositioningSeek(event, target.position + (target.playing ? (measured ?? this.seekDelayMs ?? 0) / 1000 : 0));
          return;
        }
      }
      event.finalErrorMs = error;
      this.finishPositioning(event, "measured");
    }

    finishPositioning(event, result) {
      if (this.positioning !== event) return;
      const summary = { id: event.id, reason: event.reason, at: event.at, completedAt: this.now(), result,
        primaryErrorMs: event.primaryErrorMs, finalErrorMs: event.finalErrorMs, seekDelayMs: event.seekDelayMs,
        correctionCount: event.corrected ? 1 : 0, clock: event.clock };
      this.diagnostics.events = [...this.diagnostics.events, summary].slice(-12);
      this.diagnostics.lastEvent = summary;
      this.cancelPositioning(); this.starting = null;
      if (result !== "measured") this.recoveryArmed = false;
      if (this.mayPlay() && !this.audio.seeking && result === "measured") this.audio.muted = false;
      this.setStatus(result === "measured" ? this.target()?.status || "aligning" : "aligning");
    }

    recordLargeRealignment(reason, error) {
      this.diagnostics.largeRealignments++;
      this.diagnostics.lastLargeRealignment = { reason, errorMs: Math.round(error * 1000), at: this.now() };
    }

    reconcile() {
      if (this.destroyed) return;
      if (!this.enabled) { this.setStatus("off"); return; }
      if (!this.available()) { this.stopAudio(); this.setStatus("unavailable"); return; }
      if (!this.connected) { this.stopAudio(); this.setStatus("disconnected"); return; }
      const anchor = anchorFor(this.snapshot);
      if (anchor && anchor.source !== "web") { this.stopAudio(); this.setStatus("output_unavailable"); return; }
      if (this.resumeRequired) { this.setStatus("resume_required"); return; }
      // loadedmetadata can arrive before the gesture play() resolves and before
      // clock sync starts. Do not let ordinary missing-target correction pause
      // that pending unlock; it is reconciled normally after play settles.
      if (this.activating && !this.unlocked) { this.setStatus("aligning"); return; }
      if (this.clockError || this.trackError) { this.stopAudio(); this.setStatus(this.clockError || this.trackError); return; }
      const track = this.tracks.find(entry => entry.id === this.selectedId);
      if (track?.state === "preparing") { this.setStatus("preparing"); return; }
      // A silently sampled estimate becomes active only at a real event.
      if (this.alignmentPending) this.applyPendingClock();
      const target = this.target();
      if (!this.unlocked || !target || !this.activeUrl || this.audio.readyState < 1) {
        if (!target) this.stopAudio();
        this.setStatus(this.loadedCatalog && !this.selectedId ? "no_tracks" : "aligning");
        return;
      }
      if (!target.playing) {
        if (target.holding && this.clockHoldProgram !== this.programKey
          && (!this.activeClock || this.now() - this.activeClock.sampledAt >= limits.clockEventRefreshMs)
          && (!this.pendingClock || this.now() - this.pendingClock.quality.sampledAt >= limits.clockEventRefreshMs)) {
          this.clockHoldProgram = this.programKey;
          void this.synchronize({ silent: true, reason: "transition_hold" });
        }
        if (!this.audio.paused || this.starting) this.stopAudio();
        if (this.alignmentPending && !target.tentative) {
          this.positionEvent(this.alignmentPending, target);
        }
        this.setStatus(this.positioning ? "aligning" : target.status);
        return;
      }
      if (this.positioning?.mode === "start" && !this.positioning.corrected) {
        // Fold updates received before the first real start into that start's
        // single measured correction instead of turning startup wait into a
        // fictitious running-seek delay.
        this.alignmentPending = null;
      }
      if (finite(this.audio.duration) && target.position >= this.audio.duration) { this.stopAudio(); this.setStatus(target.status); return; }
      if (this.positioning && !this.alignmentPending) {
        this.probePositioning();
        if (this.positioning) this.setStatus("aligning");
        return;
      }
      if (this.audio.paused && !this.starting) { this.start(); return; }
      if (!this.alignmentPending && (this.starting || this.audio.seeking)) {
        this.setStatus(this.starting || this.alignmentSeeking ? "aligning" : target.status); return;
      }
      const reason = this.alignmentPending;
      const correction = correctionFor(this.audio.currentTime, target.position, { force: Boolean(reason) });
      if (!correction) return;
      this.alignmentPending = null;
      if (reason) this.recoveryArmed = true;
      if (Math.abs(correction.error) < limits.discontinuityThreshold) this.recoveryArmed = true;
      if (correction.action === "seek" && (reason || this.recoveryArmed)) {
        if (!reason || (reason === "host_jump" && Math.abs(correction.error) >= limits.discontinuityThreshold)) {
          this.recordLargeRealignment(reason || "unannounced_jump", correction.error);
          this.recoveryArmed = false;
        }
        this.positionEvent(reason || "unannounced_jump", target);
      }
      this.setStatus(this.positioning || this.alignmentSeeking ? "aligning" : target.status);
    }

    start() {
      this.applyPendingClock();
      const target = this.target();
      if (!target) return;
      if (!this.activeClock || this.now() - this.activeClock.sampledAt >= limits.clockEventRefreshMs) {
        this.clockForStart = true;
        this.diagnostics.staleClockStart = { at: this.now(), ageMs: this.activeClock ? this.now() - this.activeClock.sampledAt : null,
          transition: this.diagnostics.programTransitions };
        void this.synchronize({ reason: "start_stale" });
        this.setStatus("aligning"); return;
      }
      this.recoveryArmed = true;
      this.positionEvent(this.alignmentPending || "start", target, true);
    }

    playing() {
      if (this.mayPlay()) this.probePositioning(true);
    }

    async mediaError() {
      if (!this.enabled || !this.activeUrl || this.destroyed || this.probing) return;
      const url = this.activeUrl, version = this.catalogVersion;
      if (this.audio.error?.code !== 3) {
        const operation = this.request(url, "probe", response => ({ status: response.status }), { method: "HEAD" });
        this.probing = operation;
        let result;
        try { result = await operation; } catch { result = { status: 0 }; }
        finally { if (this.probing === operation) this.probing = null; }
        if (version !== this.catalogVersion || url !== this.activeUrl || !this.enabled || this.destroyed) return;
        if (result.status === 409) {
          this.sourceTracks = this.sourceTracks.map(track => track.id === this.selectedId ? { ...track, state: "preparing" } : track);
          this.tracks = this.sourceTracks.slice();
          this.chooseTrack();
          return;
        }
        if (result.status === 403) {
          this.trackError = "unavailable"; this.stopAudio(true); this.setStatus("unavailable"); return;
        }
        if ([404, 410].includes(result.status) && !this.staleUrls.has(url)) {
          this.staleUrls.add(url); this.stopAudio(true);
          this.loadedCatalog = null;
          await this.refreshTracks();
          return;
        }
        if (result.status === 429 || result.status === 0) {
          this.trackError = result.status === 429 ? "aligning" : "disconnected";
          this.tracksRetryAt = this.now() + 5000; this.loadedCatalog = null;
          this.stopAudio(true); this.setStatus(this.trackError); return;
        }
      }
      this.failed.add(this.activeTrackKey);
      this.stopAudio(true);
      this.chooseTrack();
    }

    activate() {
      if (this.activating) return this.activating;
      if (!this.available() || !this.connected || this.destroyed) { this.reconcile(); return Promise.resolve(); }
      this.ensureAudio();
      const version = ++this.activationVersion;
      this.resumeRequired = false;
      this.unlocked = false;
      let unlocking;
      // Deliberately synchronous: the UI calls this directly from its click.
      // Unlock an unmuted element for iOS. The WAV contains silence; a retained
      // song source is muted again in this stack until it has been realigned.
      try {
        if (!this.activeUrl) this.audio.src = this.unlockSource();
        this.audio.muted = false;
        unlocking = this.audio.play();
      } catch (error) { unlocking = Promise.reject(error); }
      finally { if (this.activeUrl) this.audio.muted = true; }
      const operation = Promise.resolve(unlocking).then(async () => {
        if (version !== this.activationVersion || !this.enabled || this.destroyed) return;
        this.unlocked = true;
        this.stopAudio();
        this.releaseUnlockSource();
        await Promise.all([this.synchronize(), this.refreshTracks()]);
        this.scheduleClockFollowup();
        this.reconcile();
      }).catch(() => {
        if (version !== this.activationVersion || !this.enabled || this.destroyed) return;
        this.stopAudio();
        this.unlocked = false;
        this.resumeRequired = true;
        this.setStatus("resume_required");
      }).finally(() => {
        if (this.activating === operation) {
          this.activating = null;
          this.reconcile();
        }
      });
      this.activating = operation;
      this.schedule();
      return operation;
    }

    setEnabled(enabled) {
      if (this.destroyed) return Promise.resolve();
      this.enabled = Boolean(enabled);
      this.persist();
      if (this.enabled) return this.activate();
      this.activationVersion++;
      this.catalogVersion++;
      this.abortRequests();
      this.activating = this.syncing = this.loading = null;
      this.loadedCatalog = null;
      this.clearTrackTimers();
      this.clearClockTimers();
      this.preparation = this.nextPreparation = null;
      this.stopAudio(true);
      this.cancelTimer(this.timer);
      this.cancelTimer(this.intentTimer);
      this.timer = null;
      this.resumeRequired = false;
      this.setStatus("off");
      return Promise.resolve();
    }

    setLeadMs(value) {
      if (this.destroyed) return;
      const leadMs = preferences({ leadMs: value }).leadMs;
      if (leadMs === this.settings.leadMs) return;
      this.settings.leadMs = leadMs;
      this.persist();
      this.alignmentPending = "lead";
      this.reconcile();
    }

    selectTrack(id) {
      if (this.destroyed) return;
      if (typeof id !== "string" || !this.tracks.some(track => track.id === id)) return;
      this.settings.selectedTrackId = id;
      this.catalogVersion++;
      this.abortRequests("tracks");
      this.abortRequests("probe");
      this.loading = this.probing = null;
      this.loadedCatalog = null;
      this.selectedId = id;
      this.alignmentPending = "track";
      this.fallback = null;
      this.cancelPreparation();
      if (this.sourceTracks) this.tracks = this.sourceTracks.slice();
      for (const track of this.tracks) if (track.id === id) this.failed.delete(this.trackKey(track));
      this.persist();
      if (!this.enabled) { this.publish(); return; }
      this.chooseTrack();
      void this.refreshTracks();
    }

    resume() { return this.enabled ? this.activate() : Promise.resolve(); }

    setConnected(connected) {
      if (this.destroyed || this.connected === Boolean(connected)) return;
      this.connected = Boolean(connected);
      if (!this.connected) {
        this.clearClockTimers(); this.pendingClock = null;
        this.activationVersion++;
        this.catalogVersion++;
        this.abortRequests();
        this.syncing = this.loading = this.activating = null;
        this.loadedCatalog = null;
        this.clearTrackTimers();
        this.stopAudio();
      } else {
        this.estimator.reset();
        this.activeClock = this.pendingClock = null; this.clockRetryAt = 0;
        this.lastSyncAt = -Infinity;
        this.update(this.ctx.getSnapshot?.() || this.snapshot);
      }
      this.reconcile();
    }

    destroy() {
      this.destroyed = true;
      this.activationVersion++;
      this.catalogVersion++;
      this.abortRequests();
      this.clearTrackTimers();
      this.clearClockTimers();
      this.stopAudio(true);
      this.releaseUnlockSource();
      this.cancelTimer(this.timer);
      this.cancelTimer(this.intentTimer);
      this.unbindStream?.();
      this.listeners.forEach(remove => remove());
      instances.delete(this.root);
    }
  }

  /** R2 owns controls, busy guards and localization. Mount once per root;
   * update every accepted snapshot and forward connection state. Connection
   * errors are read from getEventSource(), rebound after reconnect. Heartbeat
   * callbacks are compatibility no-ops: they never recalibrate or correct. No SSE
   * connection or Host command is created here. Extra audio/fetch/clock/storage
   * injections make the same controller executable in Node without a DOM.
   * Restored enabled settings require a gesture; refresh never auto-unlocks.
   * Transcoding polls at most once per two seconds for sixty seconds. A
   * timed-out track uses the Host-issued original_url and retains that source
   * until the next song or explicit selection. onChange(model).tracks reports
   * delivery=original_fallback for that source regardless of Host job state;
   * R2 uses this value for its not-transcoded/latency notice.
   * Confirmed paused/ready-paused + false intent stays aligned and silent;
   * starting/ambiguous observations retain the bounded U13 waiting behaviour.
   * U13's known cost is following a false Host pause until observations recover;
   * correcting that false report belongs upstream, not to Remote inference.
   * Unmuted gesture unlock and recovery after interruption still require an
   * actual iPhone/Safari check; Node cannot qualify its autoplay policy.
   * Web background/lock-screen behaviour also requires device validation.
   */
  function mount(root, ctx) {
    if (instances.has(root)) return instances.get(root);
    const monitor = new Monitor(root, ctx);
    const controller = Object.freeze(Object.fromEntries([
      "update", "setEnabled", "setLeadMs", "selectTrack", "resume", "heartbeat", "setConnected", "destroy", "getState",
    ].map(name => [name, monitor[name].bind(monitor)])));
    instances.set(root, controller);
    return controller;
  }

  global.BilikaraEarMonitor = Object.freeze({ limits, preferences, clockSample, qualifiedClockSamples, ClockEstimator, anchorFor, projectAnchor, correctionFor, alignmentEvent, seekResumeDelay, smoothSeekDelay, mount });
})(globalThis);
