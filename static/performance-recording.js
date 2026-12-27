// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Host-local, one recording at a time. All observers and frame callbacks live
// inside start(); the last stopped snapshot is just data.
window.BilikaraPerformanceRecording = (() => {
  const eventLimit = 128, sampleLimit = 4096, stallMs = 50;
  const bucketUpperMs = [8, 12, 16, 17, 20, 25, 33, 34, 42, 50, 67, 100, 250];
  const round = n => Math.round(n * 100) / 100;
  function mediaOutput(value) {
    return {target:["local","cast","native"].includes(value?.target) ? value.target : null,
      pipeline_level:["L0","L1","L2"].includes(value?.pipeline_level) ? value.pipeline_level : null};
  }
  function ring(limit) {
    const items = [];
    let count = 0;
    return {
      add(value) { items[count++ % limit] = value; },
      values() {
        const first = count > limit ? count % limit : 0;
        return items.slice(first).concat(items.slice(0, first));
      },
      get count() { return count; },
    };
  }
  function distribution() {
    const recent = ring(sampleLimit), bins = Array(bucketUpperMs.length + 1).fill(0);
    let max = 0;
    return {
      add(ms) {
        if (!Number.isFinite(ms) || ms < 0) return;
        let i = 0;
        while (i < bucketUpperMs.length && ms > bucketUpperMs[i]) i++;
        bins[i]++;
        recent.add(ms);
        max = Math.max(max, ms);
      },
      snapshot() {
        const sorted = recent.values().sort((a, b) => a - b);
        const p = q => sorted.length ? round(sorted[Math.ceil(sorted.length * q) - 1]) : null;
        return {count:recent.count, bucket_upper_ms:bucketUpperMs, bins:bins.slice(),
          percentile_samples:sorted.length, p50_ms:p(.5), p95_ms:p(.95), p99_ms:p(.99),
          max_ms:recent.count ? round(max) : null};
      },
    };
  }

  function start({frame, nativeSnapshot, getFrozen, getDualScreen, getLayout, getMediaOutput}) {
    const began = performance.now(), startedAt = Date.now();
    const at = () => round(performance.now() - began);
    const cleanups = [];
    const environment = ring(eventLimit), stalls = ring(eventLimit), longs = ring(eventLimit);
    const transitions = ring(eventLimit), renders = ring(eventLimit);
    const measurements = ring(eventLimit), measureTimes = distribution();
    const gaps = distribution(), renderTimes = distribution(), longTimes = distribution();
    const counts = {measure:0, frozen_skips:0, columns:0, control_fit:0, title:0, title_write_read_passes:0, tray_write_read_passes:0, stage_resize:0,
      queue_resize:0, frame_writes:0, frame_changes:0, columns_changes:0, inline_scrollable_changes:0};
    let active = true, inventory = null, version = null, currentMonitor = null, geometry = {};
    let frozen = getFrozen(), dual = getDualScreen();
    let contextKey = null, timer = null, busy = false, pending = false;
    function context() {
      const row = {current_monitor:currentMonitor, position:geometry.position ?? null,
        size:geometry.size ?? null, scale:geometry.scale ?? null, dpr:window.devicePixelRatio,
        maximized:geometry.maximized ?? null, fullscreen:geometry.fullscreen ?? null,
        media_output:mediaOutput(getMediaOutput?.()),
        dual_screen:dual, frozen};
      const key = JSON.stringify(row);
      if (key !== contextKey) {
        contextKey = key;
        environment.add({at_ms:at(), ...row});
      }
    }
    async function refresh(full) {
      if (!active || !nativeSnapshot) return;
      busy = true;
      try {
        const value = await nativeSnapshot(full);
        if (!active || !value) return;
        if (full) { inventory = value.displays; version = value.webview2_version; }
        geometry = value;
        currentMonitor = value.current_monitor;
        context();
      } catch { /* Browser-only and unavailable native facts stay null. */ }
      finally {
        busy = false;
        if (pending && active) { pending = false; geometryChanged(); }
      }
    }
    function geometryChanged() {
      if (!active) return;
      context();
      if (!nativeSnapshot || timer !== null) return;
      if (busy) { pending = true; return; }
      timer = setTimeout(() => { timer = null; void refresh(false); }, 100);
    }
    context();
    void refresh(true);
    window.addEventListener("resize", geometryChanged);
    cleanups.push(() => { clearTimeout(timer); window.removeEventListener("resize", geometryChanged); });
    let mediaQuery;
    function watchDpr(event) {
      mediaQuery?.removeEventListener?.("change", watchDpr);
      if (event) geometryChanged();
      mediaQuery = window.matchMedia?.(`(resolution: ${window.devicePixelRatio}dppx)`);
      mediaQuery?.addEventListener?.("change", watchDpr);
    }
    watchDpr();
    cleanups.push(() => mediaQuery?.removeEventListener?.("change", watchDpr));

    let video = null, callback = null, last = null, lastPresented = null;
    let quality = null, dropped = 0, total = 0, qualitySeen = false, rvfc = false, skipped = 0;
    function sampleQuality() {
      const q = video?.getVideoPlaybackQuality?.();
      if (!q) return;
      qualitySeen = true;
      if (quality) {
        dropped += q.droppedVideoFrames >= quality.droppedVideoFrames
          ? q.droppedVideoFrames - quality.droppedVideoFrames : q.droppedVideoFrames;
        total += q.totalVideoFrames >= quality.totalVideoFrames
          ? q.totalVideoFrames - quality.totalVideoFrames : q.totalVideoFrames;
      }
      quality = q;
    }
    function boundary() { last = null; lastPresented = null; sampleQuality(); }
    function detachVideo() {
      boundary();
      if (callback !== null) video?.cancelVideoFrameCallback?.(callback);
      for (const name of ["pause","playing","seeking","emptied"]) video?.removeEventListener(name, boundary);
      callback = null; quality = null; video = null;
    }
    function bindVideo() {
      const next = frame?.querySelector("video") || null;
      if (video === next) return;
      detachVideo();
      video = next;
      sampleQuality();
      if (!video) return;
      for (const name of ["pause","playing","seeking","emptied"]) video.addEventListener(name, boundary);
      if (!video.requestVideoFrameCallback) return;
      rvfc = true;
      function tick(now, meta) {
        if (!active || video !== next) return;
        if (last !== null) {
          const gap = now - last;
          gaps.add(gap);
          skipped += Math.max(0, meta.presentedFrames - lastPresented - 1);
          if (gap > stallMs) stalls.add({at_ms:round(now - began), gap_ms:round(gap), monitor:currentMonitor});
        }
        last = now; lastPresented = meta.presentedFrames;
        callback = video.requestVideoFrameCallback(tick);
      }
      callback = video.requestVideoFrameCallback(tick);
    }
    bindVideo();
    if (frame) {
      const observer = new MutationObserver(bindVideo);
      observer.observe(frame, {subtree:true, childList:true});
      cleanups.push(() => observer.disconnect());
    }

    const localScripts = new Set(Array.from(document.scripts, node => node.src).filter(Boolean)
      .map(src => new URL(src, location.href)).filter(url => url.origin === location.origin)
      .map(url => url.pathname));
    let observerType = null, perfObserver, forcedLayoutScripts = 0, forcedLayoutMs = 0;
    function onEntries(entries) {
      for (const e of entries) {
        if (e.startTime < began) continue;
        longTimes.add(e.duration);
        const reported = Array.from(e.scripts || []);
        for (const script of reported) {
          if (script.forcedStyleAndLayoutDuration > 0) {
            forcedLayoutScripts++;
            forcedLayoutMs += script.forcedStyleAndLayoutDuration;
          }
        }
        const scripts = reported.sort((a,b) => b.duration - a.duration).slice(0, 4).map(s => {
          let script = null;
          try {
            const url = new URL(s.sourceURL);
            if (url.origin === location.origin && localScripts.has(url.pathname)) script = url.pathname.split("/").pop();
          } catch {}
          return {script, fn:script && /^[\w$]{1,80}$/.test(s.sourceFunctionName || "") ? s.sourceFunctionName : null,
            duration_ms:round(s.duration), forced_layout_ms:round(s.forcedStyleAndLayoutDuration || 0)};
        });
        longs.add({at_ms:round(e.startTime - began), duration_ms:round(e.duration), scripts});
      }
    }
    for (const type of ["long-animation-frame","longtask"]) {
      if (!window.PerformanceObserver?.supportedEntryTypes?.includes(type)) continue;
      try {
        perfObserver = new PerformanceObserver(list => onEntries(list.getEntries()));
        perfObserver.observe({type});
        observerType = type;
        break;
      } catch { perfObserver?.disconnect(); }
    }

    let previous = getLayout();
    const initialLayout = {...previous};
    function measure(fn) {
      const start = performance.now();
      const result = fn();
      const end = performance.now();
      const duration = end - start;
      counts.measure++;
      measureTimes.add(duration);
      const next = getLayout();
      if ((next.controls === "inline-scrollable") !== (previous.controls === "inline-scrollable")) counts.inline_scrollable_changes++;
      if (next.width !== previous.width || next.height !== previous.height) counts.frame_changes++;
      const changed = Object.keys(next).some(k => next[k] !== previous[k]);
      if (changed) transitions.add({at_ms:round(end - began), ...next});
      measurements.add({at_ms:round(start - began), duration_ms:round(duration), changed});
      previous = next;
      return result;
    }
    function snapshot() {
      sampleQuality();
      const duration = at();
      return {started_at_unix_ms:startedAt, duration_ms:duration, frozen, displays:inventory,
        webview2_version:version, environment:environment.values(), environment_count:environment.count,
        frames:{rvfc, intervals:gaps.snapshot(), dropped:qualitySeen ? dropped : null, total:qualitySeen ? total : null,
          skipped_callbacks:skipped, stall_threshold_ms:stallMs, stall_count:stalls.count, stalls:stalls.values()},
        main_thread:{observer:observerType, durations:longTimes.snapshot(), events:longs.values(),
          forced_layout_scripts:observerType === "long-animation-frame" ? forcedLayoutScripts : null,
          forced_layout_ms:observerType === "long-animation-frame" ? round(forcedLayoutMs) : null,
          poll_render:renderTimes.snapshot(), poll_events:renders.values()},
        layout:{counts:{...counts}, measure_per_s:duration ? round(1000 * counts.measure / duration) : 0,
          columns_per_s:duration ? round(1000 * counts.columns / duration) : 0,
          measurements:measurements.values(), durations:measureTimes.snapshot(),
          initial:initialLayout, transitions:transitions.values(), transition_count:transitions.count}};
    }
    return {
      counts, measure, geometryChanged, snapshot,
      controlsChanged() { frozen = getFrozen(); dual = getDualScreen(); context(); },
      render(fn) {
        const t = performance.now();
        try { return fn(); } finally {
          const ms = performance.now() - t;
          renderTimes.add(ms);
          renders.add({at_ms:round(t - began), duration_ms:round(ms)});
        }
      },
      stop() {
        active = false;
        for (const clean of cleanups) clean();
        if (perfObserver) { onEntries(perfObserver.takeRecords()); perfObserver.disconnect(); }
        detachVideo();
        return snapshot();
      },
    };
  }
  return {start, mediaOutput};
})();
