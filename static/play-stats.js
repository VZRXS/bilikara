(() => {
"use strict";
const esc = value => String(value).replace(/[&<>"]/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));
const fmt = n => Number(n).toLocaleString(document.documentElement.lang || "zh");
const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const num = (n, cls = "n") => `<span class="sr-only">${fmt(n)}</span><b class="${cls}" aria-hidden="true" data-to="${Number(n)}">${fmt(n)}</b>`;
let translate;
// English says 1 singer, not 1 singers; the other languages have one form.
const unit = (key, n, values) => tr(n === 1 ? key + "One" : key, values);
let onSnapshot, onDeleting, onDispose;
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
  const head = (eb, h, when = "") => `<div class="head-block rise" style="--i:0"><p class="sc-eb">${esc(eb)}${when ? ` · <span class="sc-when">${esc(when)}</span>` : ""}</p><h3 class="sc-h">${esc(h)}</h3></div>`;
  switch (type) {
    case "intro": {
      const sub = periodText(d);
      return `<article class="sc sc--intro" ${aria}><div class="sc-deco" style="color:#fff">${rings(40, -20, 320)}${rings(-30, 55, 240, .12)}${sparkle(80, 18, 22)}${sparkle(4, 90, 12, 400)}${sparkle(70, 70, 16, 800)}${sparkle(92, 84, 12, 1200)}</div>
        <div class="sc-inner" style="align-content:center;min-height:100%">
          ${head(tr("eb"), titleFor, sub)}
          ${R(2, `<p class="sc-p">${esc(tr("introLead"))}</p>`)}
          <div class="big rise" style="--i:2">${num(d.totals.plays)}<span class="u">${esc(unit("reqUnit", d.totals.plays))}</span></div>
          ${R(3, `<p class="sc-p">${fmt(d.totals.distinct_singers)} ${esc(unit("singers", d.totals.distinct_singers))} · ${fmt(d.totals.distinct_songs)} ${esc(unit("unique", d.totals.distinct_songs))} · ${d.totals.sessions == null ? esc(tr("account.noSessions")) : `${fmt(d.totals.sessions)} ${esc(unit("sessions", d.totals.sessions))}`}</p>`)}
          ${few}
        </div></article>`;
    }
    case "song": {
      const s = d.top_songs[0];
      const runners = d.top_songs.slice(1, 3);
      return `<article class="sc sc--song" ${aria}><div class="sc-deco" style="color:#fff">${rings(55, -15, 260, .14)}${sparkle(86, 8, 18)}${sparkle(94, 46, 12, 600)}</div>
        <div class="sc-inner">
          ${head(tr("songEb"), titleFor)}
          <div class="cover-wrap pop" style="--i:1"><div class="vinyl"></div><div class="cover">${cover(s)}</div><span class="rank-ribbon">No.1</span></div>
          ${R(2, `<p class="song-title">${esc(s.title)}</p>${s.owner_name ? `<span class="owner"><b>UP</b><span>${esc(s.owner_name)}</span></span>` : ""}`)}
          <div class="big rise" style="--i:3"><span class="u">${esc(tr("sungLead"))}</span>${num(s.count)}<span class="u">${esc(unit("times", s.count))}</span></div>
          ${s.top_singer ? R(3, `<p class="sc-p">${esc(tr("topSinger", {name:s.top_singer}))}</p>`) : ""}
          ${runners.length ? `<ol class="runners rise" style="--i:4" aria-label="${esc(tr("runner"))}">${runners.map((r, k) => `<li><span class="k">${k + 2}</span><span class="tt">${esc(r.title)}</span><span class="c">${fmt(r.count)} ${esc(unit("times", r.count))}</span></li>`).join("")}</ol>` : ""}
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
          ${R(3, `<p class="sc-p">${esc(unit("tagCount", top.count, {count:fmt(top.count)}))}</p>`)}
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
          ${R(4, `<p class="sc-p"><b style="color:#fff">${esc(deep ? tr("nightCap", {count:left}) : tr("nightLateCap"))}</b><br><span class="night-song">${esc(tr("nightSong", {date:dateText(n.latest_at, d, {month:"short", day:"numeric"}), song:n.song.title}))}${n.late_night_count > 0 ? "<br>" + esc(unit("nightCount", n.late_night_count, {count: fmt(n.late_night_count)})) : ""}</span></p>`)}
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
          <div class="big rise" style="--i:3"><span class="u">${esc(tr("kingLead"))}</span>${num(u[0].count)}<span class="u">${esc(unit("kingUnit", u[0].count))}</span></div>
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
            ${tile("t-song", tr("songT"), s.title, `${fmt(s.count)} ${unit("times", s.count)}`)}
            ${g ? tile("t-tag", tr("tagT"), "#" + g.tag, Math.round(g.count / d.totals.plays * 100) + "%") : tile("t-none", tr("tagT"), tr("none"), "—")}
            ${nt ? tile("t-night", nt.night_minutes >= 1140 ? tr("nightT") : tr("nightLateT"), nt.singer, nt.latest_local_time) : tile("t-none", tr("nightT"), tr("none"), "—")}
            ${k ? tile("t-king", tr("kingT"), k.singer, `${fmt(k.count)} ${unit("kingUnit", k.count)}`) : tile("t-none", tr("kingT"), tr("none"), "—")}
          </div>
          <div class="sum-stats rise" style="--i:2"><div>${num(d.totals.plays, "metric")}<span>${esc(tr("stPlays"))}</span></div><div>${num(d.totals.distinct_songs, "metric")}<span>${esc(tr("stSongs"))}</span></div><div>${num(d.totals.distinct_singers, "metric")}<span>${esc(tr("stSingers"))}</span></div><div>${d.totals.sessions == null ? `<b class="none">${esc(tr("account.noCount"))}</b>` : num(d.totals.sessions, "metric")}<span>${esc(tr("stSessions"))}</span></div></div>
          ${d.totals.unnamed_plays ? R(2, `<span class="anon">${esc(unit("unnamedCount", d.totals.unnamed_plays, {count:fmt(d.totals.unnamed_plays)}))}</span>`) : ""}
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

// Every place of the cards that holds a song's name, alone or in a sentence.
const NAMES = ".song-title,.runners .tt,.t-song .v,.king-fav,.night-song";
// The songs whose names the cards show, the one with the cover first.
const shownSongs = d => [...d.top_songs.slice(0, 3), d.karaoke_king[0]?.favorite_song, d.night_owl?.song].filter(Boolean);

// songDisplay(): Host only, asks for names and covers that a summary did not have.
// refresh(): Host only, fetches its snapshot after a read that was a step behind.
// bindInfo(region), closeInfo(): the Host's shared help button.
function install({t, request, workspace, modal, songDisplay, bindInfo, closeInfo, refresh = async () => {}}) {
  const entry = document.getElementById("history-stats-button");
  if (!entry) return;
  translate = t;
  const panel = document.createElement("dialog");
  panel.id = "play-stats";
  panel.setAttribute("aria-labelledby","stats-title");
  panel.innerHTML = `<header class="stats-head"><div class="stats-title-row selection-modal-head"><div class="t">
    <div class="stats-title-line cache-contextual-info-region"><h2 class="stats-title" id="stats-title" data-key="title"></h2></div>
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
  // The Host's own account, from capabilities.account_history. Without it, and
  // while nobody is signed in, the sheet stays the device report; signIn then says
  // how to see an account. An expired sign-in is not signed out. status replaces
  // the cards; fallback explains why the sheet shows this device instead.
  let own = null, signIn = false, scope = "device", singer = "", profiles = [], status = "", fallback = false;
  // seen: what the open sheet knows of the account. readTimer: the next read.
  let seen = "", access = "", readTimer = null, retries = 0;
  // slow: the shown cards have waited about a second for their successors.
  // deletions: this page's own requests that are deleting account records.
  let slowTimer = null, slow = false, deletions = 0;
  // follow: the sheet was opened before the account could be read, and the reader
  // has not chosen, slid or scrolled anything since. The account then takes its
  // place, once per opening. arrived: it has, and a screen reader is told.
  // press: a pointer that is down on the cards.
  let follow = false, arrived = false, press = null;
  // naming: the running question for song names. told: songs that the Host has
  // answered for good, by a name or by none; not asked about again before the
  // sheet is reopened or its account leaves.
  // openNames: when a song that the Host still looks up may be asked about again.
  // refusedNames: lists that the Host has refused; the same one is never sent again.
  // namesFor: the access mark that these and an end of the questions belong to.
  // askedAt: when the last question was sent, whoever it was for.
  let naming = null, told = new Set(), openNames = new Map(), refusedNames = new Set(), namesFor = null, namesOff = false, namesReread = false, askedAt = -Infinity;
  const rangeGroup = panel.querySelector(".seg");
  let controls = null, notes = null, profileSelect = null, arrival = null, info = null;
  if (bindInfo) {
    const line = panel.querySelector(".stats-title-line");
    info = document.createElement("span");
    info.className = "cache-advanced-info";
    info.hidden = true;
    info.innerHTML = `<button type="button" class="cache-advanced-info-button" aria-expanded="false" aria-describedby="stats-info"><span class="contextual-info-glyph" aria-hidden="true">i</span></button>
      <span id="stats-info" class="cache-advanced-tooltip" role="tooltip" popover="manual"></span>`;
    line.append(info);
    bindInfo(line);
  }
  let hintDismissed = false, hintTimer, drag, layoutTimer, lastDeckScroll = -Infinity;
  function hideHint() {
    clearTimeout(hintTimer);
    body.querySelector(".deck-hint")?.classList.remove("is-visible");
  }
  function dismissHint() {
    if (hintDismissed) return;
    hintDismissed = true;
    hideHint();
  }
  // A dialog above the inline sheet answers its own presses, its backdrop
  // included. The playback tray and the phone access menu, which also shows on
  // hover, are dialogs only by role: they are part of the page around the sheet.
  const LAYERS = 'dialog, [role="dialog"]:not(#stage-control-tray):not(#remote-mini-popover), .rating-modal, .selection-modal-backdrop';
  function outside(event) {
    if (phone || panel.contains(event.target) || entry.contains(event.target)) return;
    if (!event.target.closest?.(LAYERS)) close(false);
  }
  // Such a layer may leave the focus in the sheet; Escape is still its own.
  const covered = () => !phone && [...document.querySelectorAll(LAYERS)].some(layer => layer !== panel
    && layer.getClientRects().length && getComputedStyle(layer).visibility === "visible");
  // Snapshot revisions also advance for playback controls. Only changes to the
  // played records or session affect the open report.
  onSnapshot = (previous, next) => {
    const value = workspace && next.capabilities?.account_history;
    signIn = value?.status === "signedOut";
    own = typeof value?.access_revision === "string" && !signIn && value.status !== "unconfigured" ? value : null;
    if (!panel.open || exitTimer !== null) return;
    accountChanged();
    if (!previous || scope !== "device") return;
    const old = previous.session_played || [], rows = next.session_played || [];
    const changed = previous.state_epoch !== next.state_epoch ||
      previous.session_generation !== next.session_generation || old.length !== rows.length ||
      rows.some((row, i) => row.item_id !== old[i].item_id || row.threshold_reached !== old[i].threshold_reached);
    if (!changed) return;
    if (pending) dirty = true;
    else load(range, true);
  };
  const readable = () => own?.account === true && typeof own.account_revision === "string" && own.account_revision !== "";
  // Why the account cannot be read, as far as the Host has said: a sentence of
  // its own, and a few words for the line on a phone. Syncing that somebody has
  // turned off is no trouble and has no such line.
  function reason() {
    const part = own?.delete_pending === true;
    switch (own?.status) {
      case "disabled": return [tr("account.whyOff")];
      case "pending": return [tr("account.whyRestoring"), tr("account.restoring")];
      case "conflict": return [tr("account.whyConflict"), tr("account.conflict")];
      case "expired": return [tr("account.whyExpired"), tr("account.expired")];
      case "retry": return [tr("account.whyOffline"), tr("account.cannotSync")];
      case "deleting": return [tr(part ? "account.whyDeleting" : "account.whyClearing"), tr(part ? "account.deleting" : "account.deletingAll")];
      default: return [tr("account.unavailable")];
    }
  }
  function settled() { clearTimeout(slowTimer); slowTimer = null; slow = false; }
  function forgetAccount() {
    settled(); stopNaming(); told.clear();
    profiles = []; singer = "";
    if (profileSelect) { profileSelect.textContent = ""; delete profileSelect.dataset.options; }
    if (scope !== "account") return;
    data = null;
    // An unfinished swipe and queued frames hold the old cards.
    rangeSwipe?.cancel();
    cancelAnimationFrame(frame);
    clearTimeout(hintTimer);
  }
  function resetAccount() {
    forgetAccount();
    scope = "device"; status = ""; fallback = arrived = namesOff = namesReread = false; retries = 0;
    if (notes) notes.textContent = "";
  }
  function mountAccount() {
    if (Boolean(own) === Boolean(controls)) return;
    const owner = document.activeElement;
    swapControls();
    // A period button moves with its focus. Another control that left hands it on.
    if (rangeGroup.contains(owner)) owner.focus({preventScroll:true});
    else if (owner && !owner.isConnected) panel.querySelector(".icon-close").focus({preventScroll:true});
  }
  function swapControls() {
    panel.toggleAttribute("data-scoped", Boolean(own));
    panel.querySelector(".scope-chip").hidden = Boolean(own);
    if (!own) {
      controls.replaceWith(rangeGroup); notes.remove(); arrival.remove();
      controls = notes = profileSelect = arrival = null;
      rangeGroup.hidden = false;
      for (const btn of rangeGroup.children) btn.removeAttribute("aria-disabled");
      return;
    }
    controls = document.createElement("div");
    controls.className = "stats-controls";
    rangeGroup.replaceWith(controls);
    controls.innerHTML = `<div class="seg" role="group" data-scopes>
      <button type="button" data-scope="account" data-key="account.scope"></button><button type="button" data-scope="device" data-key="scopeDevice"></button></div>`;
    profileSelect = document.createElement("select");
    profileSelect.className = "stats-profile";
    profileSelect.addEventListener("change", () => choose({singer:profileSelect.value}));
    const shell = document.createElement("span"), when = document.createElement("div");
    shell.className = "stats-profile-shell"; shell.append(profileSelect);
    when.className = "stats-when"; when.append(rangeGroup, shell);
    controls.append(when);
    notes = document.createElement("div");
    notes.className = "stats-notes";
    notes.setAttribute("aria-live","polite");
    arrival = Object.assign(document.createElement("p"), {className:"sr-only"});
    arrival.setAttribute("role","status");
    arrival.toggleAttribute("data-arrival",true);
    controls.after(notes, arrival);
  }
  // The sheet opens on the account, or else on this device with the reason.
  function openView() {
    const inside = panel.contains(document.activeElement);
    cancelPendingLoad();
    resetAccount();
    mountAccount();
    access = own?.access_revision; seen = mark(); range = "all";
    if (own && readable()) { scope = "account"; follow = false; }
    else fallback = Boolean(own);
    show();
    if (inside && !panel.contains(document.activeElement)) panel.querySelector(".icon-close").focus({preventScroll:true});
  }
  function show(state = "") {
    if (scope === "account") loadAccount(false, state); else load(range);
  }
  // What the sheet may show. A changed account_revision alone only reads again.
  const mark = () => JSON.stringify([own?.access_revision, readable(), own?.status, own?.delete_pending]);
  // Records of another sign-in and records that are being deleted leave at once.
  // Other changes, such as a finished song, keep the cards until their
  // successors have been read.
  function accountChanged() {
    if (Boolean(own) !== Boolean(controls)) {
      if (scope === "account") { openView(); return; }
      // The device report goes on under the controls that come or go.
      mountAccount();
      fallback = false; seen = "";
      if (!own) { access = undefined; header(); return; }
    }
    if (!own) { signHelp(); return; }
    const now = mark(), same = now === seen, moved = own.access_revision !== access;
    seen = now; access = own.access_revision;
    if (scope !== "account") {
      if (same || followAccount()) return;
      fallback = !readable();
      header();
    } else if (status === "reason") {
      if (!same) loadAccount();
    } else if (!readable()) {
      forgetAccount();
      scope = "device"; range = "all"; active = "intro"; fallback = true; arrived = false; status = "";
      load(range);
    } else if (moved || (own.status === "deleting" && own.account_revision !== read)) {
      forgetAccount();
      retries = 0;
      loadAccount(false, moved ? "changing" : "");
    } else if (own.account_revision !== read) readSoon();
  }
  // Never under a finger, and not while this page deletes from the account.
  function followAccount() {
    if (!follow || !readable()) return false;
    if (press) follow = false;
    if (!follow || deletions) return false;
    choose({scope:"account"}, true);
    return true;
  }
  function choose(next, itself = false) {
    follow = false; arrived = itself;
    const moved = next.scope !== undefined && next.scope !== scope;
    const same = !moved && (next.range ?? range) === range && (next.singer ?? singer) === singer;
    if (exitTimer !== null || (same && (pending || data))) return;
    if (moved) {
      active = "intro";
      // Leaving the account drops its cards, singers and filter.
      forgetAccount();
      scope = next.scope; range = "all";
    }
    range = next.range ?? range; singer = next.singer ?? singer;
    fallback = false; status = ""; retries = 0;
    settled();
    show();
  }
  // Changes close together share one read, and one during a read follows it.
  // Reads that keep coming too late wait longer each time.
  function readSoon(delay = Math.min(8000, 200 * 2 ** retries)) {
    if (pending) { dirty = true; return; }
    if (readTimer !== null) return;
    readTimer = setTimeout(() => { readTimer = null; loadAccount(true, status); }, delay);
  }
  // The revision of the records that the last read asked for.
  let read = null;
  async function loadAccount(refresh = false, state = "") {
    cancelPendingLoad();
    // Nothing of an account is shown while this page deletes from it.
    if (deletions || !readable()) { data = null; status = deletions ? "changing" : "reason"; paint(); return; }
    const id = generation, controller = new AbortController(); pending = controller;
    const filtered = Boolean(singer), again = refresh && Boolean(data);
    read = own.account_revision;
    if (!again) data = null;
    status = again ? "" : state;
    if (again) header(); else paint();
    if (again && slowTimer === null && !slow) slowTimer = setTimeout(() => { slowTimer = null; slow = true; header(); }, 1000);
    const query = new URLSearchParams({scope, range, access_revision:own.access_revision});
    if (singer) query.set("singer",singer);
    let response = null, reply = null;
    try {
      response = await request("/api/stats/summary?" + query, controller.signal);
      reply = await response.json();
    } catch { /* handled below without a guess about the cause */ }
    if (id !== generation) return;
    pending = null;
    const next = reply?.data;
    if (!response?.ok || !reply?.ok || next?.scope !== scope || next.range !== range || !Number.isFinite(next.totals?.plays)) {
      refuse(response?.status, reply?.code, filtered);
      return;
    }
    if (next.access_revision !== own.access_revision) { refuse(409, "access_changed"); return; }
    // Answered for other records than the snapshot names: a deleted singer may
    // still be in it. After several in a row the old cards go too.
    if (next.account_revision !== own.account_revision) {
      if (++retries >= 5) { forgetAccount(); status = "changed"; paint(); }
      else if (!data) { status = "changing"; paint(); }
      else header();
      readSoon();
      return;
    }
    // Sync keeps no titles. A song without a known one is named by its BV id.
    for (const song of [...next.top_songs, ...next.karaoke_king.map(row => row.favorite_song), next.night_owl?.song]) {
      // A title may itself read like a BV id: what is missing is marked, not guessed.
      if (song && !song.title) { song.title = song.bvid; song.unnamed = true; }
    }
    settled();
    data = next; status = ""; retries = 0; read = next.account_revision; dirty = false;
    allHasPlays = next.records?.plays > 0;
    profiles = next.profiles || [];
    // The chosen singer was deleted: the filter goes too.
    if (singer && !profiles.some(p => p.handle === singer)) { forgetAccount(); loadAccount(); return; }
    paint({again});
    nameSongs();
  }
  function stopNaming() {
    if (!naming) return;
    clearTimeout(naming.timer); naming.controller.abort();
    naming = null;
  }
  // The cards show BV ids at once; names come later, for these cards alone. One
  // question at a time, and the Host says what is still open and when to ask.
  function nameSongs() {
    stopNaming();
    const {access_revision, account_revision} = own;
    if (namesFor !== access_revision) { namesFor = access_revision; namesOff = namesReread = false; told.clear(); openNames.clear(); refusedNames.clear(); }
    if (namesOff) return;
    const question = naming = {controller:new AbortController(), timer:null}, shown = data;
    // Every answer, a refusal too, counts only for the marks it was asked with.
    const current = () => naming === question && data === shown && panel.open && exitTimer === null && readable()
      && own.access_revision === access_revision && own.account_revision === account_revision;
    const ask = async () => {
      if (!current()) return;
      const left = [...new Set(shownSongs(shown).filter(s => s.unnamed && !told.has(s.bvid)).map(s => s.bvid))];
      if (!left.length) return;
      const now = performance.now(), bvids = left.filter(id => !(openNames.get(id) > now));
      const list = JSON.stringify([account_revision, range, singer, [...bvids].sort()]);
      if (refusedNames.has(list)) return;
      // Nobody reads a hidden page, and no two questions are less than a second apart.
      const wait = document.hidden ? 1000 : Math.max(askedAt + 1000, bvids.length ? 0 : Math.min(...left.map(id => openNames.get(id)))) - now;
      if (wait > 0) { question.timer = setTimeout(ask, Math.ceil(wait)); return; }
      askedAt = now;
      let response = null, reply = null;
      try {
        response = await songDisplay({access_revision, account_revision, range, ...(singer ? {singer} : {}), bvids}, question.controller.signal);
        reply = await response.json();
      } catch { /* the BV ids stay */ }
      if (!current()) return;
      const next = reply?.data;
      if (!response?.ok || !reply?.ok || !Array.isArray(next?.songs) || !Array.isArray(next.pending)) {
        if (response?.status === 409) refresh().catch(() => {});
        else if (reply?.code === "account_unavailable") { namesOff = true; refuse(response.status, reply.code); }
        else if (response?.status === 400) {
          // A song can leave the last 30 days without a new mark: read once more
          // and ask only if the ranking has changed. A second refusal ends it.
          refusedNames.add(list);
          if (namesReread) namesOff = true;
          else { namesReread = true; loadAccount(true); }
        }
        return;
      }
      if (next.access_revision !== access_revision || next.account_revision !== account_revision) return;
      const text = value => typeof value === "string" ? value : "";
      const songs = new Map(next.songs.filter(s => bvids.includes(s?.bvid) && text(s.title)).map(s => [s.bvid, s]));
      const again = performance.now() + Math.min(3600000, Math.max(1000, Number(next.retry_after_ms) || 0));
      for (const id of bvids) {
        if (!songs.has(id) && next.pending.includes(id)) openNames.set(id, again); else told.add(id);
      }
      if (songs.size) {
        for (const song of shownSongs(shown)) {
          const found = songs.get(song.bvid);
          if (found) Object.assign(song, {title:found.title, owner_name:song.owner_name || text(found.owner_name), cover_url:song.cover_url || text(found.cover_url)});
        }
        rename();
      }
      ask();
    };
    ask();
  }
  // Names, uploader and cover change where they stand. The cards, their counts,
  // the focus and what the reader looks at stay.
  function rename() {
    const types = cardTypes(data), cards = document.createElement("template");
    cards.innerHTML = types.map((type,i) => card(type,i,types.length,data,range,allHasPlays)).join("");
    const el = body.querySelector(`.sc[data-card="${active}"]`), track = phone ? el?.querySelector(".sc-inner") : body;
    const edge = track?.getBoundingClientRect().top;
    // The first thing below the edge, in the next card if this one is nearly past.
    const anchor = track?.scrollTop > 0 && [...track.querySelectorAll(".sc,h3,p,li,.big,.cover-wrap,.sum-tile,button")].find(n => n.getBoundingClientRect().top >= edge);
    const before = anchor && anchor.getBoundingClientRect().top;
    const old = body.querySelectorAll(NAMES), now = cards.content.querySelectorAll(NAMES);
    if (old.length !== now.length) { paint({again:true}); return; }
    // The children, not the text: the night card counts its songs on a line of their own.
    now.forEach((n, i) => { if (old[i].textContent !== n.textContent) old[i].replaceChildren(...n.childNodes); });
    const owner = cards.content.querySelector(".owner"), image = cards.content.querySelector(".cover img");
    if (owner && !body.querySelector(".owner")) body.querySelector(".song-title").after(owner);
    if (image && !body.querySelector(".cover img")) body.querySelector(".cover").append(image);
    if (anchor) track.scrollTop += anchor.getBoundingClientRect().top - before;
  }
  // Only the Host's own codes choose a state; anything else is a failed request.
  function refuse(http, code, filtered = false) {
    const late = dirty;
    forgetAccount();
    if (http === 400 && filtered) { loadAccount(); return; }
    if (code === "access_changed") {
      status = "changing"; paint();
      if (late) { readSoon(); return; }
      // The snapshot is a step behind. A newer one starts the next read itself;
      // an outdated mark is never sent again by itself.
      const id = generation, done = () => {
        if (id === generation && readTimer === null && panel.open && exitTimer === null) { status = "changed"; paint(); }
      };
      refresh().then(done, done);
      return;
    }
    status = code === "account_unavailable" ? "unavailable" : "failed";
    paint();
    if (status === "unavailable") readSoon(Math.min(30000, 2000 * 2 ** retries++));
    else if (late) readSoon();
  }
  // A quick deletion may never be seen in a snapshot, so the page that sends it
  // says when it starts and when it ends, whatever the result.
  onDeleting = active => {
    deletions += active ? 1 : -1;
    if (!panel.open || exitTimer !== null) return;
    if (scope !== "account") { if (!deletions) followAccount(); return; }
    if (active) { forgetAccount(); loadAccount(); return; }
    if (deletions) return;
    // A newer snapshot starts the next read itself and ends this generation.
    const id = generation, next = () => {
      if (id === generation && panel.open && exitTimer === null && scope === "account") loadAccount(false, "changing");
    };
    refresh().then(next, next);
  };
  // Account statistics close with the page.
  onDispose = () => { if (controls && panel.open) finishClose(false); };
  // lines stand above the cards, help behind the title's button. The desktop has
  // the room to say everything; a phone keeps only what the reader must know.
  function noteLines() {
    const [long, short] = fallback ? reason() : [], why = long ? tr("account.fallback") + " · " + long : "";
    const {sync = {}, records = {}} = scope === "account" && data || {};
    const facts = [
      sync.as_of != null && tr("account.asOf", {time:dateText(sync.as_of, data, {dateStyle:"medium", timeStyle:"short"})}),
      sync.pending > 0 && tr("account.pending", {n:fmt(sync.pending)})].filter(Boolean);
    const loading = slow && scope === "account" && data ? [tr("loading")] : [], states = [];
    if (sync.offline) states.push(tr("account.cannotSync"));
    if (records.capped && !phone) states.push(tr("account.capped"));
    if (records.delete_pending) states.push(tr("account.deleting"));
    if (!phone) {
      if (scope === "device") return {lines:why ? [why] : [], help:[]};
      return {lines:data ? [...loading, [tr("account.only"), ...facts].join(" · "), ...states] : [], help:[]};
    }
    return {lines:short ? [short] : [...loading, ...states],
      help:[[tr("account.scope"), tr("account.only")], [tr("scopeDevice"), tr("scopeStaticTip")],
        ...[...facts, records.capped && tr("account.capped"), why].filter(Boolean).map(text => ["", text])]};
  }
  // Two scopes are named in bold; everything else is a sentence of its own.
  function setHelp(rows) {
    if (!info) return;
    const colon = document.documentElement.lang === "en" ? ": " : "：", key = JSON.stringify(rows);
    info.hidden = !rows.length;
    info.querySelector("button").setAttribute("aria-label",t("common.moreInfo"));
    if (info.dataset.rows === key) return;
    info.dataset.rows = key;
    info.querySelector(".cache-advanced-tooltip").replaceChildren(...rows.map(([name, text]) => {
      const item = Object.assign(document.createElement("span"), {className:"help-item"});
      if (name) item.append(Object.assign(document.createElement("strong"), {textContent:name + colon.trimEnd()}), colon.slice(1));
      item.append(text);
      return item;
    }));
  }
  const signHelp = () => setHelp(signIn ? [["", tr("account.signIn")]] : []);
  function accountHeader() {
    const account = scope === "account" && status !== "reason";
    controls.querySelector("[data-scopes]").setAttribute("aria-label",tr("account.scopeLabel"));
    rangeGroup.setAttribute("aria-label",tr("account.rangeLabel"));
    profileSelect.setAttribute("aria-label",tr("account.profileLabel"));
    rangeGroup.hidden = status === "reason";
    profileSelect.hidden = profileSelect.parentElement.hidden = !account || !profiles.length;
    rangeGroup.parentElement.hidden = rangeGroup.hidden && profileSelect.hidden;
    if (!profileSelect.hidden) {
      const options = [["", tr("account.profiles")], ...profiles.map(p => [p.handle, p.label])], shown = JSON.stringify(options);
      if (profileSelect.dataset.options !== shown) {
        profileSelect.replaceChildren(...options.map(([value, label]) => new Option(label, value)));
        profileSelect.dataset.options = shown;
      }
      profileSelect.value = singer;
    }
    // aria-disabled keeps keyboard focus on the activated segment while it loads.
    for (const btn of controls.querySelectorAll("button")) {
      const selected = btn.dataset.scope ? btn.dataset.scope === scope : btn.dataset.range === range;
      btn.disabled = false;
      btn.setAttribute("aria-pressed",String(selected));
      if (selected && pending) { btn.setAttribute("aria-busy","true"); btn.setAttribute("aria-disabled","true"); }
      else { btn.removeAttribute("aria-busy"); btn.removeAttribute("aria-disabled"); }
    }
    const said = arrived ? tr("account.arrived") : "", {lines, help} = noteLines();
    setHelp(help);
    if (arrival.textContent !== said) arrival.textContent = said;
    if (lines.join("\n") !== [...notes.children].map(p => p.textContent).join("\n")) {
      notes.replaceChildren(...lines.map(text => Object.assign(document.createElement("p"), {className:"stats-note", textContent:text})));
    }
  }
  // Every state without cards names itself; none of them shows a number.
  function accountBlank() {
    const loading = !status || status === "changing";
    const text = status === "reason" ? reason()[0] : status === "failed" ? t("error.requestFailed") : tr(status ? "account." + status : "loading");
    if (loading) body.setAttribute("aria-busy","true"); else body.removeAttribute("aria-busy");
    body.className = "stats-body " + (loading ? "stats-skeleton" : "stats-error") + " stats-state";
    body.innerHTML = `<p ${status ? "" : 'class="sr-only" '}role="${status === "failed" ? "alert" : "status"}">${esc(text)}</p>`
      + (loading || status === "reason" ? "" : `<button type="button" class="btn44" data-act="retry">${esc(tr("retry"))}</button>`);
  }
  // A control that leaves with its view hands keyboard focus on inside the sheet.
  // Focus on the sheet itself stays: WebKit gives a pressed button none.
  function keepFocus(draw) {
    const owner = document.activeElement, inside = controls && owner !== panel && panel.contains(owner), deck = inside && owner.matches(".deck");
    draw();
    const now = document.activeElement;
    if (!inside || exitTimer !== null || (now !== panel && panel.contains(now) && now.getClientRects().length)) return;
    const next = deck && body.querySelector(".deck") || controls?.querySelector('[data-scope][aria-pressed="true"]');
    (next || panel.querySelector(".icon-close")).focus({preventScroll:true});
  }
  // Where the reader is in the shown card. The same view read again stays there.
  function place() {
    const el = body.querySelector(`.sc[data-card="${active}"]`), focus = document.activeElement;
    if (!el) return () => {};
    const card = active, top = el.querySelector(".sc-inner").scrollTop, at = card => card.offsetTop - body.firstElementChild.offsetTop, from = phone ? 0 : body.scrollTop - at(el);
    const control = !body.contains(focus) ? "" : focus.matches(".deck") ? ".deck"
      : focus.dataset.go !== undefined ? `[data-go="${focus.dataset.go}"]` : focus.dataset.act ? `[data-act="${focus.dataset.act}"]` : "";
    return () => {
      const next = body.querySelector(`.sc[data-card="${card}"]`);
      if (!next || active !== card) return;
      next.querySelector(".sc-inner").scrollTop = top;
      if (!phone) body.scrollTop = at(next) + from;
      if (control) body.querySelector(control)?.focus({preventScroll:true});
    };
  }
  function header() {
    panel.querySelectorAll("[data-key]").forEach(el => {el.textContent = tr(el.dataset.key);});
    panel.querySelector(".seg").setAttribute("aria-label",tr("title"));
    panel.querySelector(".scope-chip").title = tr("scopeStaticTip");
    panel.querySelector(".icon-close").setAttribute("aria-label",tr("close"));
    panel.querySelector(".stats-sub").textContent = periodText(data);
    if (controls) { accountHeader(); return; }
    signHelp();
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
    clearTimeout(readTimer);
    readTimer = null;
    stopNaming();
    ++generation;
    pending?.abort();
    pending = null;
  }
  // Everything that opening attached. Every way of closing ends here.
  function detach() {
    document.removeEventListener("pointerdown", outside, true);
    observer?.disconnect(); layoutObserver?.disconnect(); cancelAnimationFrame(frame);
    rangeSwipe?.destroy();
    rangeSwipe = null;
    hideHint();
    closeInfo?.();
    drag = null;
    clearTimeout(layoutTimer);
    entry.setAttribute("aria-expanded","false");
  }
  function close(restoreFocus = true) {
    if (!panel.open || exitTimer !== null) return;
    detach();
    if (reduced()) finishClose(restoreFocus);
    else {
      cancelPendingLoad();
      panel.classList.remove("is-entering");
      panel.classList.add("is-leaving");
      exitTimer = setTimeout(() => finishClose(restoreFocus), 160);
    }
  }
  function finishClose(restoreFocus) {
    detach();
    cancelPendingLoad();
    clearTimeout(exitTimer);
    exitTimer = null;
    panel.close(); panel.remove();
    body.textContent = "";
    data = null;
    if (controls) { resetAccount(); panel.querySelector(".stats-sub").textContent = ""; }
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
  function paint({again = false, ...options} = {}) {
    keepFocus(() => {
      const back = again ? place() : null;
      draw(options);
      back?.();
    });
  }
  function draw({reuseCards = false} = {}) {
    observer?.disconnect(); cancelAnimationFrame(frame);
    hideHint();
    drag = null;
    header();
    if (!data && scope === "account") { accountBlank(); return; }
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
      hintTimer = setTimeout(() => {
        hint.classList.add("is-visible");
        hintTimer = setTimeout(hideHint, 3200);
      }, 450);
    }
  }
  async function load(period, refresh = false) {
    cancelPendingLoad();
    const id = generation;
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
    active="intro"; allHasPlays=false; hintDismissed=false; follow=true; press=null; entry.setAttribute("aria-expanded","true");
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
      tree: () => {
        const periods = [{id: "all"}, {id: "30d"}];
        return controls ? [{id: "account", hidden: !readable(), children: periods}, {id: "device", children: periods}] : periods;
      },
      current: () => controls ? scope + "." + range : range,
      commit: ([first, inner]) => { if (controls) choose({scope: first, range: inner}); else { follow = false; void load(first); } },
      allowed: () => !phone && panel.open && exitTimer === null && !pending && Boolean(data),
    });
    openView();
  });
  window.addEventListener("resize",layout);
  // Whoever moves the cards is reading them. Painting leaves them at their start.
  body.addEventListener("scroll", e => { if (e.target.scrollTop > 0 || e.target.scrollLeft > 0) follow = false; }, {capture:true, passive:true});
  body.addEventListener("touchmove", () => { follow = false; }, {passive:true});
  body.addEventListener("pointerdown", e => { press = {id:e.pointerId, x:e.clientX, y:e.clientY}; });
  window.addEventListener("pointermove", e => { if (press?.id === e.pointerId && Math.hypot(e.clientX - press.x, e.clientY - press.y) > 8) follow = false; }, {passive:true});
  for (const end of ["pointerup", "pointercancel", "blur"]) window.addEventListener(end, () => { press = null; });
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
  // A page with a modal key dispatcher (Remote) routes Tab and Escape to the
  // phone sheet while it is the top layer, including its exit animation; the
  // keydown listener below stays the owner of the inline desk panel and Host.
  modal?.register("playStats", {
    rank: 13, native: true, isOpen: () => panel.open && phone, closing: () => exitTimer !== null,
    root: () => panel, initialFocus: () => panel.querySelector(".icon-close"), escape: () => close(),
  });
  // An open help bubble takes the first Escape or Back.
  const helpClosed = () => Boolean(info?.classList.contains("is-visible") && closeInfo?.());
  panel.addEventListener("cancel",e=>{e.preventDefault();if(!helpClosed())close();});
  window.BilikaraExportGuard?.bindBackdropDismiss(panel, () => phone && exitTimer === null, close);
  panel.addEventListener("keydown",e=>{
    if (exitTimer !== null) return;
    if(e.key==="Escape"){if(covered())return;e.preventDefault();e.stopPropagation();if(!helpClosed())close();}
    else if(phone && data && ["ArrowLeft","ArrowRight","Home","End"].includes(e.key) && !e.target.closest(".seg,.stats-profile")){
      e.preventDefault();const types=cardTypes(data);
      go(e.key==="Home"?0:e.key==="End"?types.length-1:types.indexOf(active)+(e.key==="ArrowLeft"?-1:1),true);
    }
  });
  panel.addEventListener("error",e=>{if(e.target.matches?.(".cover img"))e.target.remove();},true);
  panel.addEventListener("click",e=>{
    if (exitTimer !== null) return;
    const btn=e.target.closest("button"); if(!btn) return;
    if(controls && (btn.dataset.scope || btn.dataset.range || btn.dataset.act==="to-all")) return choose(btn.dataset.scope ? {scope:btn.dataset.scope} : {range:btn.dataset.range || "all"});
    if(btn.dataset.act==="retry" && scope==="account") { retries=0; return loadAccount(); }
    if(btn.dataset.range || btn.dataset.act==="to-all") follow=false;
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
window.BilikaraPlayStats = {install, sync:(previous,next)=>onSnapshot?.(previous,next),
  // Host only: this page starts or has ended deleting account records.
  deleting:active=>onDeleting?.(active), dispose:()=>onDispose?.()};
})();
