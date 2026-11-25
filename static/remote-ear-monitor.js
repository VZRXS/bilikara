/* LAN Remote ear monitor. Backend anchors are authoritative; this client only
 * estimates clock offset, projects those anchors and aligns its own audio.
 * Pure clock/projection/correction functions below have no DOM or I/O access.
 */
(function installRemoteEarMonitor(global) {
  "use strict";

  const limits = Object.freeze({
    defaultLeadMs: 200, minLeadMs: -5000, maxLeadMs: 5000,
    intentLimitMs: 3000, discontinuityThreshold: .500, startThreshold: .030, clockEventRefreshMs: 60000,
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
      this.intentStartedHostMs = null;
      this.alignmentPending = null;
      this.recoveryArmed = true;
      this.diagnostics = { largeRealignments: 0, lastLargeRealignment: null };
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
        tracks: this.tracks.map(track => ({
          id: track.id, label: track.label, state: track.state,
          // R2 uses delivery for its notice. Report the Remote's active source,
          // even while the Host still describes the transcode job as preparing.
          delivery: this.selectedId === track.id && this.activeUrl === this.fallback?.url
            && this.fallback.key === this.selectionKey(track) ? "original_fallback" : track.delivery,
        })),
        status: this.status, keyShift: finite(this.snapshot?.player_settings?.key_shift) ? this.snapshot.player_settings.key_shift : 0,
        diagnostics: { ...this.diagnostics },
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
        this.reconcile();
        if (this.mayPlay() && !this.audio.seeking) this.audio.muted = false;
      });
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
        if (!document.hidden && this.enabled) {
          this.alignmentPending = "foreground";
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
        this.alignmentPending = "clock";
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
        this.clearTrackTimers();
        this.preparation = this.nextPreparation = null;
        this.stopAudio(true);
      }
      if (programKey !== this.programKey) {
        // Refresh an old estimate only at a song boundary, before starting its
        // source. Rapid Next operations reuse the recent estimate and its RTT
        // budget; steady playback never runs a clock-refresh timer.
        if (this.unlocked && this.now() - this.lastSyncAt >= limits.clockEventRefreshMs) {
          this.estimator.reset();
          this.lastSyncAt = -Infinity;
        }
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
      try { this.audio.currentTime = target; this.alignmentSeeking = this.audio.seeking; return true; } catch { return false; }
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
      const target = this.target();
      if (!this.unlocked || !target || !this.activeUrl || this.audio.readyState < 1) {
        if (!target) this.stopAudio();
        this.setStatus(this.loadedCatalog && !this.selectedId ? "no_tracks" : "aligning");
        return;
      }
      if (!target.playing) {
        this.stopAudio();
        if (this.alignmentPending && !target.tentative) {
          this.alignmentPending = null;
          this.seek(target.position);
        }
        this.setStatus(target.status);
        return;
      }
      if (finite(this.audio.duration) && target.position >= this.audio.duration) { this.stopAudio(); this.setStatus(target.status); return; }
      if (this.audio.paused && !this.starting) { this.start(target.position); return; }
      if (this.starting || this.audio.seeking) {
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
        this.seek(correction.time);
      }
      this.setStatus(this.alignmentSeeking ? "aligning" : target.status);
    }

    start(position) {
      const version = ++this.startVersion;
      this.starting = { at: this.now(), version };
      this.alignmentPending = null;
      this.recoveryArmed = true;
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
      // This measurement includes any event/lead update received during play().
      // Do not spend a third seek on the same event after seeked fires.
      this.alignmentPending = null;
      const correction = correctionFor(this.audio.currentTime, target.position, { starting: true });
      this.lastStartErrorMs = correction?.error * 1000;
      if (correction?.action === "seek") this.seek(correction.time);
      if (!this.audio.seeking) this.audio.muted = false;
      this.setStatus(this.alignmentSeeking ? "aligning" : target.status);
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
        this.activationVersion++;
        this.catalogVersion++;
        this.abortRequests();
        this.syncing = this.loading = this.activating = null;
        this.loadedCatalog = null;
        this.clearTrackTimers();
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
      this.clearTrackTimers();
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

  global.BilikaraEarMonitor = Object.freeze({ limits, preferences, clockSample, ClockEstimator, anchorFor, projectAnchor, correctionFor, alignmentEvent, mount });
})(globalThis);
