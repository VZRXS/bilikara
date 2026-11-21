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

  // A short silent WAV unlocks the one media element in the activation stack,
  // before any clock/catalog request. It never becomes a second playback node.
  const silence = "data:audio/wav;base64,UklGRiYAAABXQVZFZm10IBAAAAABAAEAQB8AAEAfAAABAAgAZGF0YQIAAACAgA==";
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
      this.activeUrl = "";
      this.activeTrackKey = "";
      this.catalogVersion = 0;
      this.activationVersion = 0;
      this.startVersion = 0;
      this.startDelayMs = 0;
      this.intentStartedHostMs = null;
      this.rateHistory = [];
      this.lastSyncAt = -Infinity;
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
        tracks: this.tracks.map(track => ({ id: track.id, label: track.label, state: track.state, delivery: track.delivery })),
        status: this.status, keyShift: finite(this.snapshot?.player_settings?.key_shift) ? this.snapshot.player_settings.key_shift : 0,
      };
    }

    publish() {
      const model = this.getState(), signature = JSON.stringify(model);
      if (signature === this.published) return;
      this.published = signature;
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
      const heartbeat = event => {
        if (this.eventSource !== source) return;
        try { this.heartbeat(JSON.parse(event.data)); } catch { /* Ignore malformed heartbeat frames. */ }
      };
      const disconnected = () => { if (this.eventSource === source) this.setConnected(false); };
      source.addEventListener("heartbeat", heartbeat);
      source.addEventListener("error", disconnected);
      this.unbindStream = () => {
        source.removeEventListener("heartbeat", heartbeat);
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
        this.reconcile();
        if (this.mayPlay() && !this.audio.seeking) this.audio.muted = false;
      });
      this.listen(this.audio, "error", () => { void this.mediaError(); });
      this.listen(this.audio, "pause", () => {
        if (this.ownedPauses) { this.ownedPauses--; return; }
        // A browser interruption is not a Host pause. It needs another gesture.
        if (this.mayPlay() && !this.starting && !this.audio.ended) {
          this.resumeRequired = true;
          this.unlocked = false;
          this.setStatus("resume_required");
        }
      });
      const document = this.root.ownerDocument || global.document;
      this.listen(document, "visibilitychange", () => {
        if (!document.hidden && this.enabled) {
          this.update(this.ctx.getSnapshot?.() || this.snapshot);
          this.reconcile();
        }
      });
    }

    abortRequests(kind = null) {
      for (const request of this.requests) if (!kind || request.kind === kind) request.abort();
    }

    stopAudio(clear = false) {
      this.startVersion++;
      this.starting = null;
      if (!this.audio) return;
      // Mute first so an owned pause cannot be mistaken for an interruption.
      this.audio.muted = true;
      if (!this.audio.paused) this.ownedPauses = (this.ownedPauses || 0) + 1;
      this.audio.pause();
      this.audio.playbackRate = 1;
      if (clear) {
        this.activeUrl = this.activeTrackKey = "";
        this.audio.removeAttribute("src");
        this.audio.load();
      }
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

    async requestJson(url, kind) {
      const request = new global.AbortController();
      request.kind = kind;
      this.requests.add(request);
      const deadline = this.later(() => request.abort(), 8000);
      try {
        const response = await this.fetch(url, { credentials: "same-origin", cache: "no-store", signal: request.signal });
        const payload = await response.json();
        if (!response.ok || payload?.ok === false) {
          const error = new Error(payload?.code || payload?.error?.code || "ear_monitor_unavailable");
          error.status = response.status;
          throw error;
        }
        return payload.data ?? payload;
      } finally {
        this.cancelTimer(deadline);
        this.requests.delete(request);
      }
    }

    synchronize() {
      if (this.syncing) return this.syncing;
      if (!this.enabled || !this.available() || !this.connected || this.now() - this.lastSyncAt < 5000) return Promise.resolve();
      this.lastSyncAt = this.now();
      const version = this.activationVersion;
      const operation = (async () => {
        const samples = [];
        for (let i = 0; i < 8; i++) {
          const t0 = this.now();
          const data = await this.requestJson("/api/ear-monitor/clock", "clock");
          if (version !== this.activationVersion || !this.enabled || !this.available() || !this.connected || this.destroyed) return;
          samples.push(clockSample(t0, this.now(), data.host_mono_ms));
        }
        if (!this.estimator.synchronize(samples)) throw new Error("invalid_clock");
        this.clockError = null;
        this.scheduleIntentLimit();
        this.reconcile();
      })().catch(error => {
        if (version !== this.activationVersion || !this.enabled || this.destroyed) return;
        this.stopAudio();
        this.clockError = error.status === 403 ? "unavailable" : "disconnected";
        this.setStatus(this.clockError);
      }).finally(() => { if (this.syncing === operation) this.syncing = null; });
      this.syncing = operation;
      return operation;
    }

    heartbeat(payload) {
      if (this.enabled && this.connected && this.available()
        && this.estimator.heartbeat(payload?.host_mono_ms, this.now())) void this.synchronize();
    }

    scheduleIntentLimit() {
      this.cancelTimer(this.intentTimer);
      this.intentTimer = null;
      const hostNow = this.estimator.hostNow(this.now());
      if (this.enabled && finite(this.intentStartedHostMs) && finite(hostNow)
        && hostNow < this.intentStartedHostMs + limits.intentLimitMs) {
        this.intentTimer = this.later(() => { this.intentTimer = null; this.reconcile(); },
          this.intentStartedHostMs + limits.intentLimitMs - hostNow);
      }
    }

    update(snapshot) {
      if (this.destroyed || !snapshot) return;
      if (this.snapshot?.state_epoch === snapshot.state_epoch
        && finite(snapshot.state_revision) && snapshot.state_revision < this.snapshot.state_revision) return;
      this.bindStream();
      const programKey = JSON.stringify([snapshot.state_epoch, snapshot.playback_generation, snapshot.current_item?.id]);
      const catalogKey = JSON.stringify([programKey, snapshot.current_item?.artifact_set_id, snapshot.current_item?.cache_status,
        snapshot.playlist?.[0]?.id, snapshot.playlist?.[0]?.artifact_set_id, snapshot.playlist?.[0]?.cache_status]);
      if (snapshot.state_epoch !== this.snapshot?.state_epoch) {
        this.estimator.reset();
        this.lastSyncAt = -Infinity;
        this.activationVersion++;
        this.abortRequests("clock");
        this.syncing = null;
      }
      const wasAvailable = this.available();
      this.snapshot = snapshot;
      if (wasAvailable && !this.available()) {
        this.activationVersion++;
        this.catalogVersion++;
        this.abortRequests();
        this.activating = this.syncing = this.loading = null;
        this.loadedCatalog = null;
        this.lastSyncAt = -Infinity;
        this.stopAudio(true);
      }
      if (programKey !== this.programKey) {
        this.intentStartedHostMs = null;
        this.tracks = [];
        this.selectedId = "";
        this.failed.clear();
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
        || !this.snapshot?.current_item || this.snapshot.current_item.cache_status !== "ready") return Promise.resolve();
      const version = this.catalogVersion;
      const query = new URLSearchParams({ item_id: String(this.snapshot.current_item.id) });
      if (this.settings.selectedTrackId) query.set("want", this.settings.selectedTrackId);
      const operation = this.requestJson(`/api/ear-monitor/tracks?${query}`, "tracks").then(data => {
        if (version !== this.catalogVersion || !this.enabled || this.destroyed) return;
        const item = data.items?.find(entry => entry.role === "current" && String(entry.item_id) === String(this.snapshot.current_item.id)
          && entry.artifact_set_id === this.snapshot.current_item.artifact_set_id);
        this.tracks = (item?.tracks || []).filter(track => typeof track.id === "string").map(track => ({ ...track,
          url: mediaUrl(track.url), original_url: mediaUrl(track.original_url),
        }));
        this.hostSelectedId = item?.host_selected_variant_id;
        this.trackError = null;
        this.loadedCatalog = this.catalogKey;
        this.chooseTrack();
      }).catch(error => {
        if (version !== this.catalogVersion || !this.enabled || this.destroyed) return;
        this.stopAudio();
        this.trackError = error.status === 403 ? "unavailable" : "disconnected";
        this.tracksRetryAt = this.now() + 5000;
        this.setStatus(this.trackError);
      }).finally(() => { if (this.loading === operation) this.loading = null; });
      this.loading = operation;
      return operation;
    }

    trackKey(track) { return JSON.stringify([this.programKey, this.snapshot?.current_item?.artifact_set_id, track?.id, track?.delivery]); }

    supported(track) {
      if (this.failed.has(this.trackKey(track))) return false;
      if (track.state === "preparing") return true;
      if (!track.url || (track.state !== "ready" && track.delivery !== "original_fallback")) return false;
      const type = track.mime ? `${track.mime}${track.codec ? `; codecs="${track.codec}"` : ""}` : "";
      return !type || this.audio.canPlayType(type) !== "";
    }

    chooseTrack() {
      const candidates = this.tracks.filter(track => this.supported(track));
      const track = [this.selectedId, this.settings.selectedTrackId, this.hostSelectedId]
        .map(id => candidates.find(candidate => candidate.id === id)).find(Boolean) || candidates[0];
      this.selectedId = track?.id || "";
      if (!track) { this.stopAudio(true); this.setStatus("no_tracks"); return; }
      if (track.state === "preparing") { this.stopAudio(); this.setStatus("preparing"); return; }
      const key = this.trackKey(track);
      if (this.activeUrl !== track.url || this.activeTrackKey !== key) {
        this.stopAudio();
        this.activeUrl = track.url;
        this.activeTrackKey = key;
        this.audio.src = track.url;
        this.audio.load();
      }
      this.reconcile();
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
      try { this.audio.currentTime = target; return true; } catch { return false; }
    }

    reconcile() {
      if (this.destroyed) return;
      if (!this.enabled) { this.setStatus("off"); return; }
      if (!this.available()) { this.stopAudio(); this.setStatus("unavailable"); return; }
      if (!this.connected) { this.stopAudio(); this.setStatus("disconnected"); return; }
      const anchor = anchorFor(this.snapshot);
      if (anchor && anchor.source !== "web") { this.stopAudio(); this.setStatus("output_unavailable"); return; }
      if (this.resumeRequired) { this.setStatus("resume_required"); return; }
      if (this.clockError || this.trackError) { this.stopAudio(); this.setStatus(this.clockError || this.trackError); return; }
      const track = this.tracks.find(entry => entry.id === this.selectedId);
      if (track?.state === "preparing") { this.setStatus("preparing"); return; }
      const target = this.target();
      if (!this.unlocked || !target || !this.activeUrl || this.audio.readyState < 1) {
        if (!target) this.stopAudio();
        this.setStatus(this.loadedCatalog && !this.selectedId ? "no_tracks" : "aligning");
        return;
      }
      if (!target.playing) {
        this.stopAudio();
        if (!target.tentative && Math.abs(this.audio.currentTime - target.position) > .020) this.seek(target.position);
        this.setStatus(target.status);
        return;
      }
      if (finite(this.audio.duration) && target.position >= this.audio.duration) { this.stopAudio(); this.setStatus(target.status); return; }
      if (this.audio.paused && !this.starting) { this.start(target.position); return; }
      if (this.starting || this.audio.seeking) { this.setStatus("aligning"); return; }
      const correction = correctionFor(this.audio.currentTime, target.position);
      if (!correction) return;
      if (correction.action === "seek") this.seek(correction.time);
      if (this.audio.playbackRate !== correction.playbackRate) {
        this.audio.playbackRate = correction.playbackRate;
        this.rateHistory.push({ at: this.now(), rate: correction.playbackRate });
        this.rateHistory = this.rateHistory.slice(-20);
      }
      this.setStatus(correction.action === "none" && !target.tentative ? "aligned" : "aligning");
    }

    start(position) {
      const version = ++this.startVersion;
      this.starting = { at: this.now(), version };
      this.audio.muted = true;
      this.audio.playbackRate = 1;
      this.seek(position + this.startDelayMs / 1000);
      this.setStatus("aligning");
      let playing;
      try { playing = this.audio.play(); } catch (error) { playing = Promise.reject(error); }
      Promise.resolve(playing).catch(error => {
        if (version !== this.startVersion || !this.enabled || this.destroyed) return;
        this.starting = null;
        if (error.name === "NotAllowedError") {
          this.unlocked = false;
          this.resumeRequired = true;
          this.setStatus("resume_required");
        } else if (error.name !== "AbortError") void this.mediaError();
      });
    }

    playing() {
      if (!this.mayPlay() || !this.starting) return;
      this.startDelayMs = clamp(this.now() - this.starting.at, 0, 1000);
      this.starting = null;
      const target = this.target();
      const correction = correctionFor(this.audio.currentTime, target.position, { starting: true });
      this.lastStartErrorMs = correction?.error * 1000;
      if (correction?.action === "seek") this.seek(correction.time);
      if (!this.audio.seeking) this.audio.muted = false;
      this.setStatus(target.status);
    }

    async mediaError() {
      if (!this.enabled || !this.activeUrl || this.destroyed) return;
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
      this.audio.muted = true;
      if (!this.activeUrl) this.audio.src = silence;
      let unlocking;
      // Deliberately synchronous: the UI calls this directly from its click.
      try { unlocking = this.audio.play(); } catch (error) { unlocking = Promise.reject(error); }
      const operation = Promise.resolve(unlocking).then(async () => {
        if (version !== this.activationVersion || !this.enabled || this.destroyed) return;
        this.unlocked = true;
        this.stopAudio();
        await Promise.all([this.synchronize(), this.refreshTracks()]);
        this.reconcile();
      }).catch(() => {
        if (version !== this.activationVersion || !this.enabled || this.destroyed) return;
        this.unlocked = false;
        this.resumeRequired = true;
        this.setStatus("resume_required");
      }).finally(() => { if (this.activating === operation) this.activating = null; });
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
      this.settings.leadMs = preferences({ leadMs: value }).leadMs;
      this.persist();
      this.reconcile();
    }

    selectTrack(id) {
      if (this.destroyed) return;
      if (typeof id !== "string" || !this.tracks.some(track => track.id === id)) return;
      this.settings.selectedTrackId = id;
      this.selectedId = id;
      for (const track of this.tracks) if (track.id === id) this.failed.delete(this.trackKey(track));
      this.persist();
      if (!this.enabled) { this.publish(); return; }
      this.chooseTrack();
    }

    resume() { return this.enabled ? this.activate() : Promise.resolve(); }

    setConnected(connected) {
      if (this.destroyed || this.connected === Boolean(connected)) return;
      this.connected = Boolean(connected);
      if (!this.connected) {
        this.activationVersion++;
        this.catalogVersion++;
        this.abortRequests();
        this.syncing = this.loading = this.activating = null;
        this.loadedCatalog = null;
        this.stopAudio();
      } else {
        this.estimator.reset();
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
      this.stopAudio(true);
      this.cancelTimer(this.timer);
      this.cancelTimer(this.intentTimer);
      this.unbindStream?.();
      this.listeners.forEach(remove => remove());
      instances.delete(this.root);
    }
  }

  /** R2 owns controls, busy guards and localization. Mount once per root;
   * update every accepted snapshot and forward connection state. Heartbeats
   * are read from getEventSource(), rebound on update after reconnect. No SSE
   * connection or Host command is created here. Extra audio/fetch/clock/storage
   * injections make the same controller executable in Node without a DOM.
   * Restored enabled settings require a gesture; refresh never auto-unlocks.
   * Web background/lock-screen and iOS interruptions require device validation.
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

  global.BilikaraEarMonitor = Object.freeze({ limits, preferences, clockSample, ClockEstimator, anchorFor, projectAnchor, correctionFor, mount });
})(globalThis);
