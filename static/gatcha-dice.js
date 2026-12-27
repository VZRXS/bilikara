// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Shared pixel dice for the Host and Remote Gacha draw. Presentation only: the
// caller keeps its draw sequence, busy guard and result state. play() waits for
// the caller's request and finishes one complete throw before resolving, so a
// fast response never cuts the animation short and a slow one loops in place.
(function () {
  "use strict";

  // Frame table of static/pic/gatcha-dice.json (Aseprite array layout).
  // scripts/generate_gatcha_dice.py regenerates both; a contract test keeps
  // the tags and durations equal.
  const FRAME_SIZE = 32;
  const IDLE_FRAME = 0;
  const TUMBLE_FIRST = 1;
  const TUMBLE_FRAMES = 10;
  const TUMBLE_MS = 60;
  const SETTLE_FIRST = 11;
  const SETTLE_MS = [60, 60, 70, 70, 80, 90, 120];
  const THEMES = ["light", "dark", "blue"];
  // Art-pixel offsets. The die rests with its sprite row 28 on the ground line.
  const INTRO_X = [0, -1, -2, -3, -4, -4, -4, -3, -3, -2];
  const INTRO_Y = [5, 11, 15, 16, 14, 9, 1, 4, 5, 2];
  const HOLD_Y = [4, 8, 11, 12, 11, 8, 4, 1, 0, 2];
  const SETTLE_X = [-1, 0, 0, 0, 0, 0, 0];
  const SHAKE_X = [1, -1, 1, -1, 0];
  const SLOW_NOTICE_MS = 4000;
  const REVEAL_MS = 260;
  const prefetchedCovers = new WeakMap();

  function prefetchCover(candidate, url) {
    if (!candidate || typeof candidate !== "object" || !url) return;
    const image = new Image();
    image.alt = "";
    image.referrerPolicy = "no-referrer";
    image.decoding = "async";
    image.src = url;
    prefetchedCovers.set(candidate, { url, image });
    if (typeof image.decode === "function") image.decode().catch(() => {});
  }

  function takeCoverPrefetch(candidate, url) {
    const cover = prefetchedCovers.get(candidate);
    prefetchedCovers.delete(candidate);
    return cover && cover.url === url ? cover.image : null;
  }

  function takePrefetchedCover(candidate, url) {
    const image = takeCoverPrefetch(candidate, url);
    if (image && image.complete && image.naturalWidth) return image;
    return null;
  }

  function prefersReducedMotion() {
    return Boolean(window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches);
  }

  function currentTheme() {
    const theme = document.documentElement.getAttribute("data-theme");
    return THEMES.indexOf(theme) >= 0 ? theme : "light";
  }

  function spriteUrl(theme) {
    return "/pic/gatcha-dice-" + theme + ".png";
  }

  function randomFace() {
    return 1 + Math.floor(Math.random() * 6);
  }

  function settleFrames(face, stars) {
    const base = SETTLE_FIRST + (face - 1) * SETTLE_MS.length;
    return SETTLE_MS.map((ms, index) => ({
      f: base + index, x: SETTLE_X[index], y: 0, ms,
      puff: index >= 1 && index <= 3 ? index : 0,
      star: stars && index >= 4 ? index - 3 : 0,
    }));
  }

  function create(stage) {
    if (!stage || stage.querySelector(".gatcha-dice-canvas")) return null;
    const canvas = document.createElement("canvas");
    canvas.className = "gatcha-dice-canvas";
    canvas.setAttribute("aria-hidden", "true");
    stage.appendChild(canvas);
    const context = canvas.getContext("2d");
    if (!context) {
      canvas.remove();
      return null;
    }
    const pose = { f: IDLE_FRAME, x: 0, y: 0, puff: 0, star: 0 };
    let sprite = null;
    let loadingTheme = "";
    let pixel = 0;
    let columns = 0;
    let rows = 0;
    let colors = { shadow: "", puff: "", accent: "" };
    let run = 0;
    let playing = false;
    let wake = null;
    let revealTimer = 0;

    function setPhase(phase) {
      stage.dataset.dicePhase = phase;
    }

    function readColors() {
      const style = getComputedStyle(stage);
      colors = {
        shadow: style.getPropertyValue("--gatcha-dice-shadow").trim() || "rgba(0, 0, 0, 0.2)",
        puff: style.getPropertyValue("--gatcha-dice-puff").trim() || "rgba(0, 0, 0, 0.35)",
        accent: style.getPropertyValue("--accent").trim() || "#d05a3f",
      };
    }

    function loadTheme() {
      const theme = currentTheme();
      if (theme === loadingTheme) return;
      loadingTheme = theme;
      readColors();
      const image = new Image();
      image.decoding = "async";
      image.onload = () => {
        if (loadingTheme !== theme) return;
        sprite = image;
        stage.dataset.diceTheme = theme;
        stage.dataset.diceReady = "true";
        draw();
      };
      image.onerror = () => {
        if (loadingTheme === theme && !sprite) stage.dataset.diceReady = "false";
      };
      image.src = spriteUrl(theme);
    }

    function visible() {
      return stage.isConnected && stage.getClientRects().length > 0 && !document.hidden;
    }

    // A hidden stage pauses the waiting loop; the size observer and document
    // visibility changes resume it without polling.
    function wakeIfVisible() {
      if (wake && visible()) {
        const resume = wake;
        wake = null;
        resume();
      }
    }

    function untilVisible() {
      return new Promise((resolve) => { wake = resolve; });
    }

    function resize() {
      const box = stage.getBoundingClientRect();
      if (!box.width || !box.height) return;
      const ratio = window.devicePixelRatio || 1;
      const scale = parseFloat(getComputedStyle(stage).getPropertyValue("--gatcha-dice-scale")) || 3;
      // Whole device pixels per art pixel keep every sprite pixel square.
      pixel = Math.max(1, Math.round(scale * ratio));
      columns = Math.max(1, Math.floor(box.width * ratio / pixel));
      rows = Math.max(1, Math.floor(box.height * ratio / pixel));
      if (canvas.width !== columns * pixel) canvas.width = columns * pixel;
      if (canvas.height !== rows * pixel) canvas.height = rows * pixel;
      canvas.style.width = canvas.width / ratio + "px";
      canvas.style.height = canvas.height / ratio + "px";
      // Center on a whole device pixel so the art grid stays sharp.
      canvas.style.left = Math.floor((box.width * ratio - canvas.width) / 2) / ratio + "px";
      draw();
      wakeIfVisible();
    }

    function draw() {
      if (!pixel) return;
      context.clearRect(0, 0, canvas.width, canvas.height);
      context.imageSmoothingEnabled = false;
      const ground = rows - 3;
      const x = Math.floor(columns / 2) + pose.x;
      const y = pose.y;
      const rect = (left, top, width, height) => context.fillRect(left * pixel, top * pixel, width * pixel, height * pixel);
      context.fillStyle = colors.shadow;
      const half = Math.max(5, 10 - Math.floor(y / 3));
      rect(x - half + 2, ground - 1, 2 * half - 4, 1);
      rect(x - half, ground, 2 * half, 1);
      rect(x - half + 2, ground + 1, 2 * half - 4, 1);
      if (sprite) {
        context.drawImage(sprite, pose.f * FRAME_SIZE, 0, FRAME_SIZE, FRAME_SIZE,
          (x - FRAME_SIZE / 2) * pixel, (ground - 28 - y) * pixel, FRAME_SIZE * pixel, FRAME_SIZE * pixel);
      }
      if (pose.puff) {
        context.fillStyle = colors.puff;
        const spread = pose.puff * 3;
        [-1, 1].forEach((side) => {
          const puffX = x + side * (11 + spread);
          rect(puffX - 1, ground - 1 - pose.puff, 2, 2);
          rect(puffX + side * 3, ground - pose.puff, 1, 1);
        });
      }
      if (pose.star) {
        context.fillStyle = colors.accent;
        const star = (left, top, size) => {
          rect(left, top, 1, 1);
          if (size >= 2) { rect(left - 1, top, 3, 1); rect(left, top - 1, 1, 3); }
          if (size >= 3) { rect(left - 2, top, 1, 1); rect(left + 2, top, 1, 1); rect(left, top - 2, 1, 1); rect(left, top + 2, 1, 1); }
        };
        star(x - 13, ground - 27, pose.star);
        star(x + 12, ground - 21, Math.max(1, pose.star - 1));
      }
    }

    // Frame sequences are scheduled by elapsed time, so dropped frames do not
    // stretch the animation. A timer bounds every sequence in case the page is
    // hidden and animation frames stop.
    function sequence(frames, token) {
      const starts = [];
      let total = 0;
      frames.forEach((frame) => { starts.push(total); total += frame.ms; });
      return new Promise((resolve) => {
        let shown = -1;
        let done = false;
        let timer = 0;
        const begin = performance.now();
        const finish = () => {
          if (done) return;
          done = true;
          clearTimeout(timer);
          if (token === run) {
            Object.assign(pose, { puff: 0, star: 0 }, frames[frames.length - 1]);
            draw();
          }
          resolve();
        };
        // Nothing is scheduled for a hidden or superseded stage.
        if (token !== run || !visible()) {
          finish();
          return;
        }
        timer = setTimeout(finish, total + 120);
        const step = (now) => {
          if (done) return;
          if (token !== run || !visible()) {
            finish();
            return;
          }
          const elapsed = now - begin;
          if (elapsed >= total) {
            finish();
            return;
          }
          let index = frames.length - 1;
          while (index > 0 && starts[index] > elapsed) index -= 1;
          if (index !== shown) {
            shown = index;
            Object.assign(pose, { puff: 0, star: 0 }, frames[index]);
            draw();
          }
          requestAnimationFrame(step);
        };
        requestAnimationFrame(step);
      });
    }

    function tumble(xs, ys) {
      return ys.map((y, index) => ({ f: TUMBLE_FIRST + index, x: xs ? xs[index] : pose.x, y, ms: TUMBLE_MS }));
    }

    function setDimmed(dimmed) {
      stage.classList.toggle("is-dimmed", dimmed);
    }

    async function play(request, options) {
      const settings = options || {};
      const token = ++run;
      let outcome = "";
      const settled = Promise.resolve(request).then(() => { outcome = "ok"; }, () => { outcome = "fail"; });
      const slowTimer = typeof settings.onSlow === "function"
        ? setTimeout(() => { if (!outcome && token === run) settings.onSlow(); }, SLOW_NOTICE_MS)
        : 0;
      setDimmed(false);
      playing = true;
      try {
        if (prefersReducedMotion() || !sprite || !visible()) {
          setPhase("still");
          await settled;
        } else {
          setPhase("intro");
          await sequence(tumble(INTRO_X, INTRO_Y), token);
          let loops = 0;
          while (!outcome && token === run) {
            if (!visible()) {
              // Hidden workspace or background page: wait without frames or timers.
              setPhase("paused");
              await Promise.race([settled, untilVisible()]);
              wake = null;
              continue;
            }
            setPhase("hold");
            await sequence(tumble(null, HOLD_Y), token);
            loops += 1;
            stage.dataset.diceLoops = String(loops);
          }
          await settled;
          if (token !== run) return;
          if (!visible()) {
            // The result arrived while hidden: show the final state, no animation.
            const frames = settleFrames(randomFace(), false);
            Object.assign(pose, { puff: 0, star: 0 }, frames[frames.length - 1]);
            draw();
          } else if (outcome === "ok") {
            setPhase("settle");
            await sequence(settleFrames(randomFace(), true), token);
            pose.star = 0;
            draw();
          } else {
            setPhase("fail");
            const frames = settleFrames(randomFace(), false);
            await sequence(frames, token);
            const last = frames[frames.length - 1].f;
            await sequence(SHAKE_X.map((x) => ({ f: last, x, y: 0, ms: 50 })), token);
          }
        }
        if (token === run) {
          setDimmed(outcome === "fail");
          setPhase(outcome === "fail" ? "failed" : "done");
        }
      } finally {
        clearTimeout(slowTimer);
        if (token === run) playing = false;
      }
    }

    // Reveal the result block once it is visible: a four-step pixel pop, or a
    // short opacity fade under reduced motion. The node is retained.
    function reveal(target) {
      if (!target) return Promise.resolve();
      const name = prefersReducedMotion() ? "is-gatcha-fade-in" : "is-gatcha-pixel-pop";
      clearTimeout(revealTimer);
      target.classList.remove("is-gatcha-fade-in", "is-gatcha-pixel-pop");
      void target.offsetWidth;
      target.classList.add(name);
      return new Promise((resolve) => {
        revealTimer = setTimeout(() => {
          target.classList.remove(name);
          resolve();
        }, prefersReducedMotion() ? 160 : REVEAL_MS);
      });
    }

    // A shown result yields space on compact layouts (see gatcha-dice.css).
    function setResult(shown) {
      const value = shown ? "true" : "false";
      if (stage.dataset.diceResult !== value) stage.dataset.diceResult = value;
    }

    // Leaving a result or failure for the idle view clears the failure dim.
    // A draw in progress keeps its own state.
    function reset() {
      if (playing) return;
      setDimmed(false);
      if (stage.dataset.dicePhase !== "idle") setPhase("idle");
    }

    setPhase("idle");
    loadTheme();
    if (typeof ResizeObserver === "function") new ResizeObserver(resize).observe(stage);
    else window.addEventListener("resize", resize);
    if (typeof document.addEventListener === "function") document.addEventListener("visibilitychange", wakeIfVisible);
    if (typeof MutationObserver === "function") {
      new MutationObserver(loadTheme).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    }
    resize();
    return { play, reveal, reset, setResult, stage };
  }

  window.BilikaraGatchaDice = {
    create,
    prefetchCover,
    takeCoverPrefetch,
    takePrefetchedCover,
    prefersReducedMotion,
    frames: { size: FRAME_SIZE, idle: IDLE_FRAME, tumbleFirst: TUMBLE_FIRST, tumbleFrames: TUMBLE_FRAMES,
      tumbleMs: TUMBLE_MS, settleFirst: SETTLE_FIRST, settleMs: SETTLE_MS.slice() },
    themes: THEMES.slice(),
  };
})();
