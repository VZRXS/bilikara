(() => {
"use strict";
const esc = value => String(value).replace(/[&<>"]/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));
const fmt = n => Number(n).toLocaleString(document.documentElement.lang || "zh");
const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const num = (n, cls = "n") => `<span class="sr-only">${fmt(n)}</span><b class="${cls}" aria-hidden="true" data-to="${Number(n)}">${fmt(n)}</b>`;
let translate;
let onSnapshot;
const tr = (key, values) => translate("stats." + key, values);
function dateText(seconds, d, options = {}) {
  const locale = document.documentElement.lang || "zh";
  try { return new Intl.DateTimeFormat(locale, {...options, timeZone:d.timezone}).format(seconds*1000); }
  catch { return new Intl.DateTimeFormat(locale, {...options, timeZone:"UTC"}).format((seconds+d.utc_offset_minutes*60)*1000); }
}
function periodText(d) {
  if (!d || d.from == null) return "";
  const start = dateText(d.from, d);
  return d.range === "all" ? tr("since",{date:start}) : start + " – " + dateText(d.to,d);
}
function cover(song) {
  const hue = Array.from(song.bvid).reduce((h,c) => (h*31+c.charCodeAt(0))%360, 0);
  const url = window.BilikaraSongDetail?.normalizeBilibiliImageUrl?.(song.cover_url) || song.cover_url || "";
  return coverSVG(hue, "") + (/^https?:\/\//i.test(url) ? `<img alt="" referrerpolicy="no-referrer" src="${esc(url)}">` : "");
}

const sparkle = (x, y, s, d = 0) => `<svg aria-hidden="true" style="left:${x}%;top:${y}%;width:${s}px;height:${s}px" viewBox="0 0 24 24"><path class="twinkle" style="animation-delay:${d}ms" fill="currentColor" d="M12 0C13 8 16 11 24 12 16 13 13 16 12 24 11 16 8 13 0 12 8 11 11 8 12 0Z"/></svg>`;
const rings = (x, y, s, op = .18) => `<svg aria-hidden="true" style="left:${x}%;top:${y}%;width:${s}px;height:${s}px;opacity:${op}" viewBox="0 0 200 200"><g class="spin-slow" fill="none" stroke="currentColor"><circle cx="100" cy="100" r="96" stroke-dasharray="2 6"/><circle cx="100" cy="100" r="76"/><circle cx="100" cy="100" r="56" stroke-dasharray="14 8"/><circle cx="100" cy="100" r="36"/></g></svg>`;
function coverSVG(hue, label) {
  return `<svg viewBox="0 0 160 90" aria-hidden="true"><defs><linearGradient id="cg${hue}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue} 70% 55%)"/><stop offset="1" stop-color="hsl(${(hue+50)%360} 65% 28%)"/></linearGradient></defs><rect width="160" height="90" fill="url(#cg${hue})"/><g fill="none" stroke="rgba(255,255,255,.35)" stroke-width="2">${[0,1,2,3,4,5,6,7,8,9,10,11].map(i=>`<line x1="${20+i*10}" x2="${20+i*10}" y1="${45-((i*37)%22)}" y2="${45+((i*37)%22)}"/>`).join("")}</g><text x="10" y="80" fill="#fff" font-size="10" font-weight="700" font-family="sans-serif" opacity=".9">${esc(label)}</text></svg>`;
}
function clockSVG(time) {
  const [h, m] = time.split(":").map(Number);
  const ha = ((h % 12) + m / 60) * 30, ma = m * 6;
  const ticks = Array.from({ length: 12 }, (_, i) => { const a = i * 30 * Math.PI / 180; return `<line x1="${60 + 46 * Math.sin(a)}" y1="${60 - 46 * Math.cos(a)}" x2="${60 + 52 * Math.sin(a)}" y2="${60 - 52 * Math.cos(a)}" stroke="rgba(255,233,168,${i === 5 ? 1 : .5})" stroke-width="${i === 5 ? 3 : 1.5}"/>`; }).join("");
  return `<svg class="night-clock pop rise" style="--i:1" viewBox="0 0 120 120" aria-hidden="true"><defs><radialGradient id="cf"><stop offset="0" stop-color="#2a2366"/><stop offset="1" stop-color="#0c1236"/></radialGradient></defs><circle cx="60" cy="60" r="56" fill="url(#cf)" stroke="#ffe9a8" stroke-opacity=".6"/>${ticks}<text x="79" y="94" text-anchor="middle" font-size="9" fill="#ffe9a8" font-family="sans-serif">5</text><line class="hand" style="--from:${ha-160}deg" x1="60" y1="60" x2="${60+26*Math.sin(ha*Math.PI/180)}" y2="${60-26*Math.cos(ha*Math.PI/180)}" stroke="#fff" stroke-width="4" stroke-linecap="round"/><line class="hand" style="--from:${ma-300}deg" x1="60" y1="60" x2="${60+40*Math.sin(ma*Math.PI/180)}" y2="${60-40*Math.cos(ma*Math.PI/180)}" stroke="#ffe9a8" stroke-width="2.5" stroke-linecap="round"/><circle cx="60" cy="60" r="4" fill="#ffe9a8"/></svg>`;
}
const moon = `<svg aria-hidden="true" class="night-moon" viewBox="0 0 100 100"><defs><mask id="mm"><rect width="100" height="100" fill="#fff"/><circle cx="64" cy="40" r="34" fill="#000"/></mask></defs><circle cx="50" cy="50" r="34" fill="#ffe9a8" mask="url(#mm)" opacity=".85"/></svg>`;
const crown = `<svg class="crown pop" style="--i:0" viewBox="0 0 96 72" aria-hidden="true"><path d="M8 62 4 18l24 20L48 6l20 32 24-20-4 44Z" fill="#fff8e0" stroke="#7a4a05" stroke-width="3" stroke-linejoin="round"/><rect x="8" y="58" width="80" height="10" rx="3" fill="#7a4a05"/><circle cx="48" cy="40" r="6" fill="#d05a3f"/><circle cx="26" cy="46" r="4" fill="#3a7bd5"/><circle cx="70" cy="46" r="4" fill="#2b7b60"/></svg>`;
const micArt = `<svg class="empty-art pop" style="--i:0" viewBox="0 0 120 120" aria-hidden="true"><circle cx="60" cy="60" r="56" fill="var(--accent-soft)"/><rect x="46" y="22" width="28" height="48" rx="14" fill="none" stroke="var(--accent)" stroke-width="5"/><path d="M36 58c0 14 10.7 24 24 24s24-10 24-24M60 82v16M46 98h28" fill="none" stroke="var(--accent)" stroke-width="5" stroke-linecap="round"/><path class="twinkle" fill="var(--accent)" d="M92 18c.6 5 2.6 7 7.6 7.6-5 .6-7 2.6-7.6 7.6-.6-5-2.6-7-7.6-7.6 5-.6 7-2.6 7.6-7.6Z"/></svg>`;

function card(type, i, n, d, range, allHasPlays) {
  const monthlyEmpty = type === "empty" && range === "30d" && allHasPlays;
  const titleFor = { intro: range === "all" ? tr("introAll") : tr("introMonth"), song: tr("songT"), tag: tr("tagT"), night: tr("nightT"), king: tr("kingT"), summary: range === "all" ? tr("sumAll") : tr("sumMonth"), empty: monthlyEmpty ? tr("emptyMT") : tr("emptyT") }[type];
  const aria = `data-card="${type}" aria-roledescription="slide" role="group" aria-label="${esc(((i + 1) + " / " + n) + " · " + titleFor)}"`;
  const few = d.totals.plays > 0 && d.totals.plays < 5 ? `<span class="chip-few rise" style="--i:6">${esc(tr("few"))}</span>` : "";
  const R = (k, html) => `<div class="rise" style="--i:${k}">${html}</div>`;
  const head = (eb, h, k = 0) => `<div class="head-block rise" style="--i:${k}"><p class="sc-eb">${esc(eb)}</p><h3 class="sc-h">${esc(h)}</h3></div>`;
  switch (type) {
    case "intro": {
      const sub = periodText(d);
      return `<article class="sc sc--intro" ${aria}><div class="sc-deco" style="color:#fff">${rings(40, -20, 320)}${rings(-30, 55, 240, .12)}${sparkle(80, 18, 22)}${sparkle(4, 90, 12, 400)}${sparkle(70, 70, 16, 800)}${sparkle(30, 84, 12, 1200)}</div>
        <div class="sc-inner" style="align-content:center;min-height:100%">
          ${head(tr("eb") + " · " + sub, titleFor)}
          ${R(2, `<p class="sc-p">${esc(tr("introLead"))}</p>`)}
          <div class="big rise" style="--i:2">${num(d.totals.plays)}<span class="u">${esc(tr("reqUnit"))}</span></div>
          ${R(3, `<p class="sc-p">${fmt(d.totals.distinct_singers)} ${esc(tr("singers"))} · ${fmt(d.totals.distinct_songs)} ${esc(tr("unique"))} · ${fmt(d.totals.sessions)} ${esc(tr("sessions"))}</p>`)}
          ${few}
        </div></article>`;
    }
    case "song": {
      const s = d.top_songs[0];
      const runners = d.top_songs.slice(1, 3);
      return `<article class="sc sc--song" ${aria}><div class="sc-deco" style="color:#fff">${rings(55, -15, 260, .14)}${sparkle(86, 8, 18)}${sparkle(8, 40, 12, 600)}</div>
        <div class="sc-inner">
          ${head(tr("songEb"), titleFor)}
          <div class="cover-wrap pop" style="--i:1"><div class="vinyl"></div><div class="cover">${cover(s)}</div><span class="rank-ribbon">No.1</span></div>
          ${R(2, `<p class="song-title">${esc(s.title)}</p><span class="owner"><b>UP</b><span>${esc(s.owner_name)}</span></span>`)}
          <div class="big rise" style="--i:3"><span class="u">${esc(tr("sungLead"))}</span>${num(s.count)}<span class="u">${esc(tr("times"))}</span></div>
          ${s.top_singer ? R(3, `<p class="sc-p">${esc(tr("topSinger", {name:s.top_singer}))}</p>`) : ""}
          ${runners.length ? `<ol class="runners rise" style="--i:4" aria-label="${esc(tr("runner"))}">${runners.map((r, k) => `<li><span class="k">${k + 2}</span><span class="tt">${esc(r.title)}</span><span class="c">${fmt(r.count)} ${esc(tr("times"))}</span></li>`).join("")}</ol>` : ""}
          ${few}
        </div></article>`;
    }
    case "tag": {
      const top = d.top_tags[0], pct = Math.round(top.count / d.totals.plays * 100);
      return `<article class="sc sc--tag" ${aria}><div class="sc-deco" style="color:#fff">${rings(50, 50, 300, .12)}${sparkle(84, 14, 20)}${sparkle(12, 78, 14, 500)}</div>
        <div class="sc-inner">
          ${head(tr("tagEb"), titleFor)}
          <div class="tag-hero pop" style="--i:1">${esc(top.tag)}</div>
          ${R(2, `<p class="sc-p">${esc(tr("tagOf"))}</p>`)}
          <div class="big rise" style="--i:3">${num(pct)}<span class="u">%</span></div>
          ${R(3, `<p class="sc-p">${esc(tr("tagCount", {count:fmt(top.count)}))}</p>`)}
          <ul class="tag-bars rise" style="--i:4">${d.top_tags.slice(0, 5).map((g, k) => { const p = Math.round(g.count / d.totals.plays * 100); return `<li><span class="nm">${esc(g.tag)}</span><span class="track"><span class="bar-fill" style="--i:${k};width:${Math.max(4, p / (top.count / d.totals.plays * 100) * 100)}%"></span></span><span class="pc">${p}%</span></li>`; }).join("")}</ul>
          ${few}
        </div></article>`;
    }
    case "night": {
      const n = d.night_owl, [h, m] = n.latest_local_time.split(":").map(Number), left = (5 * 60) - (h * 60 + m), deep = h < 5;
      return `<article class="sc sc--night" ${aria}><div class="sc-deco" style="color:#ffe9a8">${moon}${sparkle(10, 10, 10)}${sparkle(24, 30, 6, 300)}${sparkle(70, 52, 8, 700)}${sparkle(40, 88, 7, 1100)}${sparkle(88, 80, 10, 1500)}${sparkle(55, 20, 6, 900)}</div>
        <div class="sc-inner">
          ${head(tr("nightEb"), deep ? titleFor : tr("nightLateT"))}
          ${clockSVG(n.latest_local_time)}
          ${R(2, `<p class="night-user">${esc(n.singer)}</p>`)}
          <div class="big night-time rise" style="--i:3"><span class="n">${esc(n.latest_local_time)}</span></div>
          ${R(4, `<p class="sc-p"><b style="color:#fff">${esc(deep ? tr("nightCap", {count:left}) : tr("nightLateCap"))}</b><br>${esc(tr("nightSong", {date:dateText(n.latest_at, d, {month:"short", day:"numeric"}), song:n.song.title}))}${n.late_night_count > 0 ? "<br>" + esc(tr("nightCount", {count: fmt(n.late_night_count)})) : ""}</p>`)}
          ${few}
        </div></article>`;
    }
    case "king": {
      const u = d.karaoke_king;
      const pod = [u[1], u[0], u[2]].map((x, k) => { const cls = ["p2", "p1", "p3"][k]; return x ? `<div class="${cls}"><span>${esc(x.singer)}</span><i style="--i:${k}">${["2", "1", "3"][k]}</i></div>` : `<div class="${cls}" aria-hidden="true"><span>&nbsp;</span><i style="--i:${k};opacity:.35"></i></div>`; }).join("");
      return `<article class="sc sc--king" ${aria}><div class="sc-deco" style="color:#fff">${rings(-20, -20, 280, .35)}${sparkle(84, 10, 22)}${sparkle(10, 22, 14, 500)}${sparkle(78, 60, 12, 900)}</div>
        <div class="sc-inner">
          ${head(tr("kingEb"), titleFor)}
          ${crown}
          ${R(2, `<p class="king-name">${esc(u[0].singer)}</p>`)}
          <div class="big rise" style="--i:3"><span class="u">${esc(tr("kingLead"))}</span>${num(u[0].count)}<span class="u">${esc(tr("kingUnit"))}</span></div>
          ${u[0].favorite_song ? R(3, `<p class="sc-p king-fav">${esc(tr("kingFav", {song:u[0].favorite_song.title, count:fmt(u[0].favorite_song.count)}))} · ${esc(tr("kingShare", {percent:Math.round(u[0].share*100)}))}</p>`) : ""}
          <div class="podium rise" style="--i:4" role="list">${pod}</div>
          ${few}
        </div></article>`;
    }
    case "summary": {
      const s = d.top_songs[0], g = d.top_tags[0], nt = d.night_owl, k = d.karaoke_king[0];
      const tile = (cls, l, v, m) => `<div class="sum-tile ${cls}"><span class="l">${esc(l)}</span><span class="v">${esc(v)}</span><span class="m">${esc(m)}</span></div>`;
      return `<article class="sc sc--summary" ${aria}><div class="sc-inner">
          ${head(tr("sumEb"), titleFor)}
          <div class="sum-grid rise" style="--i:1">
            ${tile("t-song", tr("songT"), s.title, `${fmt(s.count)} ${tr("times")}`)}
            ${g ? tile("t-tag", tr("tagT"), "#" + g.tag, Math.round(g.count / d.totals.plays * 100) + "%") : tile("t-none", tr("tagT"), tr("none"), "—")}
            ${nt ? tile("t-night", nt.night_minutes >= 1140 ? tr("nightT") : tr("nightLateT"), nt.singer, nt.latest_local_time) : tile("t-none", tr("nightT"), tr("none"), "—")}
            ${k ? tile("t-king", tr("kingT"), k.singer, `${fmt(k.count)} ${tr("kingUnit")}`) : tile("t-none", tr("kingT"), tr("none"), "—")}
          </div>
          <div class="sum-stats rise" style="--i:2"><div>${num(d.totals.plays, "metric")}<span>${esc(tr("stPlays"))}</span></div><div>${num(d.totals.distinct_songs, "metric")}<span>${esc(tr("stSongs"))}</span></div><div>${num(d.totals.distinct_singers, "metric")}<span>${esc(tr("stSingers"))}</span></div><div>${num(d.totals.sessions, "metric")}<span>${esc(tr("stSessions"))}</span></div></div>
          ${d.totals.unnamed_plays ? R(2, `<span class="anon">${esc(tr("unnamedCount",{count:fmt(d.totals.unnamed_plays)}))}</span>`) : ""}
          ${few}
          <button type="button" class="btn44 rise" style="--i:3" data-act="replay">${esc(tr("replay"))}</button>
        </div></article>`;
    }
    case "empty":
      return `<article class="sc sc--empty" ${aria}><div class="sc-inner">
          ${micArt}
          ${R(1, `<h3 class="sc-h">${esc(titleFor)}</h3>`)}
          ${R(2, `<p class="sc-p">${esc(monthlyEmpty ? tr("emptyMB") : tr("emptyB"))}</p>`)}
          ${monthlyEmpty ? `<button type="button" class="btn44 primary rise" style="--i:3" data-act="to-all">${esc(tr("toAll"))}</button>` : ""}
        </div></article>`;
  }
}

function cardTypes(data) {
  if (!data.totals.plays) return ["empty"];
  const types = ["intro"];
  if (data.top_songs.length) types.push("song");
  if (!data.tag_unavailable && data.top_tags.length) types.push("tag");
  if (data.night_owl) types.push("night");
  if (data.karaoke_king.length) types.push("king");
  return [...types,"summary"];
}

function install({t, request, workspace, modal}) {
  const entry = document.getElementById("history-stats-button");
  if (!entry) return;
  translate = t;
  const panel = document.createElement("dialog");
  panel.id = "play-stats";
  panel.setAttribute("aria-labelledby","stats-title");
  panel.innerHTML = `<header class="stats-head"><div class="stats-title-row selection-modal-head"><div class="t">
    <h2 class="stats-title" id="stats-title" data-key="title"></h2>
    <div class="stats-meta"><span class="scope-chip is-static"><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg><span data-key="scopeDevice"></span></span><p class="stats-sub"></p></div></div>
    <button class="banner-close icon-close" type="button" data-act="close"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg></button></div>
    <div class="seg" role="group"><button type="button" data-range="all" data-key="all"></button><button type="button" data-range="30d" data-key="month"></button></div>
    </header><div class="stats-body"></div>`;
  const body = panel.querySelector(".stats-body");
  const remotePhone = workspace ? null : matchMedia("(max-width: 700px)");
  const phoneMode = () => remotePhone ? remotePhone.matches : document.documentElement.dataset.hostLayout === "portrait";
  let active = "intro", range = "all", data = null, allHasPlays = false, pending = null;
  let observer, layoutObserver, rangeSwipe, frame, generation = 0;
  let phone = false, dirty = false, exitTimer = null;
  let hintDismissed = false, hintTimer, drag, layoutTimer, lastDeckScroll = -Infinity, tap = null;
  function hideHint() {
    clearTimeout(hintTimer);
    body.querySelector(".deck-hint")?.classList.remove("is-visible");
  }
  function dismissHint() {
    if (hintDismissed) return;
    hintDismissed = true;
    hideHint();
  }
  function outside(event) {
    if (!phone && !panel.contains(event.target) && !entry.contains(event.target)) close(false);
  }
  // Snapshot revisions also advance for playback controls. Only changes to the
  // played records or session affect the open report.
  onSnapshot = (previous, next) => {
    if (!panel.open || exitTimer !== null || !previous) return;
    const old = previous.session_played || [], rows = next.session_played || [];
    const changed = previous.state_epoch !== next.state_epoch ||
      previous.session_generation !== next.session_generation || old.length !== rows.length ||
      rows.some((row, i) => row.item_id !== old[i].item_id || row.threshold_reached !== old[i].threshold_reached);
    if (!changed) return;
    if (pending) dirty = true;
    else load(range, true);
  };
  function header() {
    panel.querySelectorAll("[data-key]").forEach(el => {el.textContent = tr(el.dataset.key);});
    panel.querySelector(".seg").setAttribute("aria-label",tr("title"));
    panel.querySelector(".scope-chip").title = tr("scopeStaticTip");
    panel.querySelector(".icon-close").setAttribute("aria-label",tr("close"));
    panel.querySelector(".stats-sub").textContent = periodText(data);
    for (const btn of panel.querySelectorAll("[data-range]")) {
      btn.setAttribute("aria-pressed", String(btn.dataset.range === range));
      btn.disabled = !!pending && btn.dataset.range === range;
      if (btn.disabled) btn.setAttribute("aria-busy","true"); else btn.removeAttribute("aria-busy");
    }
  }
  function overlay(opening) {
    phone = phoneMode();
    const parent = phone ? document.body : workspace || entry.closest(".queue-panel");
    parent.append(panel);
    document.documentElement.classList.toggle("stats-modal-open",phone);
    if (!workspace) entry.closest(".queue-panel").classList.toggle("stats-remote-open", !phone);
    workspace?.classList.toggle("stats-workspace-open",!phone);
    panel.className = (phone ? "phone-mode" : "desk-mode") + (opening ? " is-entering" : "");
    panel.toggleAttribute("data-cover-native-dock", phone);
    if (phone) panel.setAttribute("aria-modal", "true"); else panel.removeAttribute("aria-modal");
    if (phone) panel.showModal(); else panel.show();
    // Only the phone sheet is modal; the inline desk panel keeps its own keys.
    if (phone) modal?.opened("playStats"); else modal?.closed("playStats");
  }
  function cancelPendingLoad() {
    dirty = false;
    ++generation;
    pending?.abort();
    pending = null;
  }
  function close(restoreFocus = true) {
    if (!panel.open || exitTimer !== null) return;
    document.removeEventListener("pointerdown", outside, true);
    observer?.disconnect(); layoutObserver?.disconnect(); cancelAnimationFrame(frame);
    rangeSwipe?.destroy();
    hideHint();
    drag = null;
    clearTimeout(layoutTimer);
    entry.setAttribute("aria-expanded","false");
    if (reduced()) finishClose(restoreFocus);
    else {
      cancelPendingLoad();
      panel.classList.remove("is-entering");
      panel.classList.add("is-leaving");
      exitTimer = setTimeout(() => finishClose(restoreFocus), 160);
    }
  }
  function finishClose(restoreFocus) {
    cancelPendingLoad();
    clearTimeout(exitTimer);
    exitTimer = null;
    panel.close(); panel.remove();
    body.textContent = "";
    data = null;
    document.documentElement.classList.remove("stats-modal-open");
    workspace?.classList.remove("stats-workspace-open");
    if (!workspace) entry.closest(".queue-panel").classList.remove("stats-remote-open");
    if (restoreFocus && entry.getClientRects().length) entry.focus({preventScroll:true});
    // Report the close after restoring focus: a layer still open above the
    // entry (for example a later binding sheet) then takes focus back.
    modal?.closed("playStats");
  }
  function animate(el) {
    if (el.classList.contains("play")) return;
    el.classList.add("play");
    if (reduced()) return;
    const start = performance.now() + 140;
    const numbers = Array.from(el.querySelectorAll("[data-to]"));
    if (!numbers.length) return;
    function tick(now) {
      if (!panel.open || exitTimer !== null || !el.isConnected) return;
      let complete = true;
      for (const number of numbers) {
        const target = Number(number.dataset.to);
        const fraction = reduced() ? 1 : Math.max(0, Math.min(1, (now-start)/(target>=1000 ? 1200 : 900)));
        number.textContent = fmt(Math.round(target*(1-(1-fraction)**3)));
        complete = complete && fraction === 1;
      }
      if (!complete) requestAnimationFrame(tick);
    }
    requestAnimationFrame(tick);
  }
  function go(index, smooth) {
    const track = phone ? body.querySelector(".deck") : body;
    if (!track) return;
    const i = Math.max(0,Math.min(track.children.length-1,index)), el = track.children[i];
    if (!el) return;
    const behavior = smooth && !reduced() ? "smooth" : "auto";
    if (phone) {
      if (el.dataset.card !== active) dismissHint();
      track.scrollTo({left:el.offsetLeft-track.firstElementChild.offsetLeft,behavior});
    }
    else track.scrollTo({top:el.offsetTop-track.firstElementChild.offsetTop,behavior});
  }
  function paint({reuseCards = false} = {}) {
    observer?.disconnect(); cancelAnimationFrame(frame);
    hideHint();
    drag = null;
    header();
    if (!data) {
      body.className = "stats-body stats-skeleton"; body.setAttribute("aria-busy","true");
      body.innerHTML = `<span class="sr-only" role="status">${esc(tr("loading"))}</span>`; return;
    }
    body.removeAttribute("aria-busy");
    const types = cardTypes(data);
    if (!types.includes(active)) active = types[0];
    const existingCards = reuseCards ? Array.from(body.querySelectorAll(".sc")) : [];
    const cards = existingCards.length ? "" : types.map((type,i) => card(type,i,types.length,data,range,allHasPlays)).join("");
    body.className = phone ? "stats-body deck-wrap" + (types.length===1?" single":"") : "stats-body desk-scroll";
    const many = types.length > 1;
    body.innerHTML = phone ? `<div class="progress" ${many?"":"hidden"}>
      ${types.map((_,i)=>`<button type="button" data-go="${i}" aria-label="${i+1} / ${types.length}"></button>`).join("")}</div>
      <div class="deck" tabindex="0" role="region" aria-roledescription="carousel" aria-label="${esc(tr("title"))}">${cards}</div>
      <span class="sr-only" aria-live="polite"></span>
      ${many ? `<span class="deck-hint" aria-hidden="true"><svg viewBox="0 0 18 18"><path class="hint-trail" d="M2.25 6.75h2.25M1.5 11.25h3"/><path class="hint-chevron" d="m7.5 3.75 5.25 5.25-5.25 5.25"/></svg></span>` : ""}` : cards;
    if (!phone) {
      for (const el of existingCards) {
        el.classList.remove("is-active");
        el.removeAttribute("aria-hidden");
        el.removeAttribute("inert");
        el.querySelectorAll("button").forEach(btn=>btn.removeAttribute("tabindex"));
        body.append(el);
      }
      observer = new IntersectionObserver(entries => {
        if (exitTimer !== null || !body.contains(entries[0]?.target)) return;
        for (const e of entries) if(e.isIntersecting) animate(e.target);
        const rect = body.getBoundingClientRect();
        active = Array.from(body.children).find(el=>el.getBoundingClientRect().bottom>rect.top+12)?.dataset.card || active;
      },{root:body,threshold:[0,.2,.6]});
      for (const el of body.children) observer.observe(el);
      const index = types.indexOf(active);
      if(index>0) body.scrollTop = body.children[index].offsetTop-body.firstElementChild.offsetTop;
      return;
    }
    const track=body.querySelector(".deck");
    track.append(...existingCards);
    const hint = body.querySelector(".deck-hint"), count = body.querySelector(".sr-only[aria-live]");
    const currentDeck = () => exitTimer === null && track.isConnected && track.parentElement === body;
    let selected;
    const select = i => {
      if (!currentDeck() || i === selected) return;
      if (selected !== undefined) dismissHint();
      selected = i;
      const cards=Array.from(track.children);
      active=types[i];
      for(const [j,el] of cards.entries()) {
        el.classList.toggle("is-active",j===i);
        el.setAttribute("aria-hidden",String(j!==i));
        el.toggleAttribute("inert",j!==i);
        el.querySelectorAll("button").forEach(btn=>btn.tabIndex=j===i?0:-1);
      }
      body.querySelectorAll("[data-go]").forEach((btn,j)=>{
        btn.classList.toggle("done", j < i);
        btn.setAttribute("aria-current",String(i===j));
      });
      count.textContent=(i+1)+" / "+types.length;
      animate(cards[i]);
    };
    track.addEventListener("scroll",()=>{
      if (!currentDeck()) return;
      lastDeckScroll = performance.now();
      if (phone !== phoneMode()) scheduleLayout();
      cancelAnimationFrame(frame);
      frame=requestAnimationFrame(()=>{
        if (!currentDeck()) return;
        const step=track.children[1] ? track.children[1].offsetLeft-track.children[0].offsetLeft : 1;
        select(Math.min(types.length-1,Math.max(0,Math.round(track.scrollLeft/step))));
      });
    },{passive:true});
    select(types.indexOf(active)); go(types.indexOf(active),false);
    if (hint && !hintDismissed && selected < types.length-1) {
      hintTimer = setTimeout(() => hint.classList.add("is-visible"), 450);
    }
  }
  async function load(period, refresh = false) {
    const id = ++generation;
    pending?.abort();
    const controller = new AbortController(); pending=controller;
    range=period;
    if (!refresh) { data=null; paint(); }
    try {
      const response=await request("/api/stats/summary?range="+period,controller.signal);
      const reply=await response.json();
      if (!response.ok || !reply.ok || reply.data?.scope!=="device" || reply.data.range!==period) throw new Error();
      if (id!==generation) return;
      data=reply.data; if(period==="all") allHasPlays=data.totals.plays>0;
      pending=null; paint();
      if (dirty) { dirty=false; load(range, true); }
    } catch {
      if (id!==generation) return;
      hideHint();
      pending=null; header(); body.removeAttribute("aria-busy"); body.className="stats-body stats-error";
      body.innerHTML=`<p role="alert">${esc(t("error.requestFailed"))}</p><button type="button" class="btn44" data-act="retry">${esc(tr("retry"))}</button>`;
    }
  }
  function scheduleLayout() {
    clearTimeout(layoutTimer);
    layoutTimer = setTimeout(layout, 120);
  }
  function layout() {
    if (!panel.open || exitTimer !== null) return;
    if (!entry.getClientRects().length) { close(); return; }
    if (phone === phoneMode() || drag) return;
    if (phone && performance.now() - lastDeckScroll < 120) { scheduleLayout(); return; }
    rangeSwipe?.cancel(); panel.close(); overlay(false); paint({reuseCards:true});
  }
  entry.addEventListener("click",()=>{
    if (exitTimer !== null) {
      clearTimeout(exitTimer);
      exitTimer = null;
      panel.classList.remove("is-leaving");
      if (phone !== phoneMode()) { panel.close(); overlay(true); }
    } else {
      if (panel.open) { close(); return; }
      overlay(true);
    }
    active="intro"; allHasPlays=false; hintDismissed=false; entry.setAttribute("aria-expanded","true");
    panel.querySelector(".icon-close").focus({preventScroll:true});
    layoutObserver = new MutationObserver(records=>{
      layout();
      if(panel.open && exitTimer === null && records.some(r=>r.attributeName==="lang")) paint();
    });
    layoutObserver.observe(document.documentElement,{attributes:true,attributeFilter:["lang","data-host-layout","data-host-page"]});
    if(workspace) layoutObserver.observe(workspace,{attributes:true,attributeFilter:["hidden","inert"]});
    layoutObserver.observe(entry,{attributes:true,attributeFilter:["class"]});
    document.addEventListener("pointerdown", outside, true);
    rangeSwipe = window.BilikaraSubTabSwipe?.bind(body, {
      scope: () => "play-stats",
      tree: () => [{id: "all"}, {id: "30d"}],
      current: () => range,
      commit: ([period]) => { void load(period); },
      allowed: () => !phone && panel.open && exitTimer === null && !pending && Boolean(data),
    });
    load("all");
  });
  window.addEventListener("resize",layout);
  function startDrag(id, x) { drag = {id, x}; }
  function moveDrag(id, x) {
    if (drag?.id === id && Math.abs(x - drag.x) > 8) dismissHint();
  }
  function finishDrag(id) {
    if (!drag || (id !== undefined && drag.id !== id)) return;
    drag = null;
    if (phone !== phoneMode()) scheduleLayout();
  }
  // Touch events keep reporting movement when native scrolling cancels a pointer.
  body.addEventListener("touchstart", e => {
    if (e.touches.length === 1 && e.target.closest(".deck")) startDrag("touch", e.touches[0].clientX);
    else finishDrag("touch");
  }, {passive:true});
  body.addEventListener("touchmove", e => {
    if (e.touches.length === 1) moveDrag("touch", e.touches[0].clientX);
  }, {passive:true});
  body.addEventListener("touchend", () => finishDrag("touch"), {passive:true});
  body.addEventListener("touchcancel", () => finishDrag("touch"), {passive:true});
  body.addEventListener("pointerdown", e => {
    if (e.pointerType !== "touch" && e.isPrimary && e.button === 0 && e.target.closest(".deck")) startDrag(e.pointerId, e.clientX);
  });
  window.addEventListener("pointermove", e => moveDrag(e.pointerId, e.clientX), {passive:true});
  window.addEventListener("pointerup", e => finishDrag(e.pointerId));
  window.addEventListener("pointercancel", e => finishDrag(e.pointerId));
  window.addEventListener("blur", () => finishDrag());
  // Stories-style paging on phone cards: a touch or pen tap on the left third
  // of the visible card goes back, the rest goes forward. A mouse click keeps
  // its existing meaning (mouse users drag, use the arrows or the progress).
  // Card controls keep their own action; drags (native scrolling), long
  // presses and text selections never page, and the ends stay put. Paging
  // goes through go(), so the hint, the aria-live count and reduced motion
  // follow the existing rules. Ranges stay on the segmented control.
  // A press that starts on a control, or while text is selected (the tap
  // that clears it), is not a page tap even if its click lands on the card.
  const tapControls = "button, a, input, select, textarea, summary, label, [role='button'], [contenteditable='true']";
  const selecting = () => {
    const selection = window.getSelection?.();
    return Boolean(selection && !selection.isCollapsed && String(selection).trim());
  };
  body.addEventListener("pointerdown", e => {
    tap = phone && e.isPrimary && e.button === 0 && e.pointerType !== "mouse" && e.target.closest(".deck")
      && !e.target.closest(tapControls) && !selecting()
      ? {id: e.pointerId, x: e.clientX, y: e.clientY, at: performance.now()} : null;
  }, true);
  window.addEventListener("pointermove", e => {
    if (tap?.id === e.pointerId && Math.hypot(e.clientX - tap.x, e.clientY - tap.y) > 10) tap = null;
  }, {passive: true});
  window.addEventListener("pointercancel", e => { if (tap?.id === e.pointerId) tap = null; });
  function tapPage(e) {
    const gesture = tap;
    tap = null;
    const track = phone && data && exitTimer === null ? e.target.closest(".deck") : null;
    if (!track || !gesture || !e.detail || track.children.length < 2) return false;
    if (e.target.closest(tapControls)) return false;
    if (Math.hypot(e.clientX - gesture.x, e.clientY - gesture.y) > 10 || performance.now() - gesture.at > 500) return false;
    if (selecting()) return false;
    // The card under the finger, even while a snap is still settling.
    const step = track.children[1].offsetLeft - track.children[0].offsetLeft;
    const current = Math.max(0, Math.min(track.children.length - 1, Math.round(track.scrollLeft / step)));
    const rect = track.children[current].getBoundingClientRect();
    const target = current + (e.clientX - rect.left < rect.width / 3 ? -1 : 1);
    if (target >= 0 && target < track.children.length) go(target, true);
    return true;
  }
  // A page with a modal key dispatcher (Remote) routes Tab and Escape to the
  // phone sheet while it is the top layer, including its exit animation; the
  // keydown listener below stays the owner of the inline desk panel and Host.
  modal?.register("playStats", {
    rank: 13, native: true, isOpen: () => panel.open && phone, closing: () => exitTimer !== null,
    root: () => panel, initialFocus: () => panel.querySelector(".icon-close"), escape: () => close(),
  });
  panel.addEventListener("cancel",e=>{e.preventDefault();close();});
  panel.addEventListener("keydown",e=>{
    if (exitTimer !== null) return;
    if(e.key==="Escape"){e.preventDefault();e.stopPropagation();close();}
    else if(phone && data && ["ArrowLeft","ArrowRight","Home","End"].includes(e.key) && !e.target.closest(".seg")){
      e.preventDefault();const types=cardTypes(data);
      go(e.key==="Home"?0:e.key==="End"?types.length-1:types.indexOf(active)+(e.key==="ArrowLeft"?-1:1),true);
    }
  });
  panel.addEventListener("error",e=>{if(e.target.matches?.(".cover img"))e.target.remove();},true);
  panel.addEventListener("click",e=>{
    if (exitTimer !== null) return;
    if (tapPage(e)) return;
    const btn=e.target.closest("button"); if(!btn) return;
    if(btn.dataset.range && btn.dataset.range!==range) return void load(btn.dataset.range);
    const action=btn.dataset.act;
    if(action==="close") return close();
    if(action==="to-all" || action==="retry") return void load(action==="to-all"?"all":range);
    if(!data) return;
    const types=cardTypes(data);
    if(btn.dataset.go!==undefined) go(Number(btn.dataset.go),true);
    else if(action==="replay") {
      body.querySelectorAll(".play").forEach(el=>el.classList.remove("play")); active=types[0]; paint();
      if (phone) body.querySelector(".deck").focus(); else panel.querySelector(".icon-close").focus();
    }
  });
}
window.BilikaraPlayStats = {install, sync:(previous,next)=>onSnapshot?.(previous,next)};
})();
