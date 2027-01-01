// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(() => {
"use strict";
const esc = value => String(value).replace(/[&<>"]/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));
const fmt = n => Number(n).toLocaleString(document.documentElement.lang || "zh");
const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const num = (n, cls = "n") => `<span class="sr-only">${fmt(n)}</span><b class="${cls}" aria-hidden="true" data-to="${Number(n)}">${fmt(n)}</b>`;
let translate;
let onSnapshot, onConnection, onConfirm, onDispose, onDeleting;
const tr = (key, values) => translate("stats." + key, values);
// English says 1 singer, not 1 singers; the other languages have one form.
const unit = (key, n, values) => tr(n === 1 ? key + "One" : key, values);
function dateText(seconds, d, options = {}) {
  const locale = document.documentElement.lang || "zh";
  try { return new Intl.DateTimeFormat(locale, {...options, timeZone:d.timezone}).format(seconds*1000); }
  catch { return new Intl.DateTimeFormat(locale, {...options, timeZone:"UTC"}).format((seconds+d.utc_offset_minutes*60)*1000); }
}
function periodText(d) {
  // Before the first sync there is no recorded period to name.
  if (!d || d.from == null || (d.scoped && d.scope === "account" && d.sync?.as_of == null)) return "";
  if (d.scope === "session") return dateText(d.from, d, {dateStyle:"medium"});
  const start = dateText(d.from, d);
  return d.range === "all" ? tr("since",{date:start}) : start + " – " + dateText(d.to,d);
}
function cover(song) {
  const hue = Array.from(song.bvid).reduce((h,c) => (h*31+c.charCodeAt(0))%360, 0);
  const url = window.BilikaraSongDetail?.normalizeBilibiliImageUrl?.(song.cover_url) || song.cover_url || "";
  return coverSVG(hue, "") + (/^https?:\/\//i.test(url) ? `<img alt="" referrerpolicy="no-referrer" src="${esc(url)}">` : "");
}

// Without a place of its own a star stands in the corner of its card.
const sparkle = (x = 0, y = 0, s = 12, d = 0) => `<svg class="spark" aria-hidden="true" style="--x:${x}%;--y:${y}%;--s:${s}px" viewBox="0 0 24 24"><path class="twinkle" style="animation-delay:${d}ms" fill="currentColor" d="M12 0C13 8 16 11 24 12 16 13 13 16 12 24 11 16 8 13 0 12 8 11 11 8 12 0Z"/></svg>`;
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

// Scoped summaries (d.scoped) come from capabilities.stats_v2. A metric the Host
// could not compute carries a reason in availability; it is never shown as zero.
// Tags belong to videos of Bilibili, so their share is one of those plays only.
function tagPlays(d) { return d.tag_plays > 0 ? d.tag_plays : d.totals.plays; }
function emptyKind(d) {
  if (d.legacy_delete_pending) return "hidden";
  if (d.scope === "account" && d.sync?.as_of == null && !(d.legacy?.songs > 0)) return "waiting";
  // Older details were dropped, so an empty selection is not "never sung".
  if (d.coverage?.trimmed || d.coverage?.partial_30d || d.legacy?.capped) return "kept";
  return d.range === "30d" && d.lifetime?.confirmed_plays > 0 ? "month" : "none";
}
function scopedTitle(type, d) {
  if (!d.scoped) return "";
  const month = d.range === "30d", session = d.scope === "session";
  switch (type) {
    case "intro": return tr(session ? "v2.introSession" : month ? "introMonth" : "introAll");
    case "night": return tr(d.night_owl.night_minutes >= 1140 ? "nightT" : "v2.lastEnd");
    case "board": return tr("v2.boardT");
    case "summary": return tr(month ? "sumMonth" : "sumAll");
    case "empty": return tr({waiting:"v2.waitT", kept:"v2.emptyKept", hidden:"v2.emptyHidden", month:"emptyMT", none:"v2.noPlays"}[emptyKind(d)]);
    default: return "";
  }
}
// What a displayed metric leaves out, next to the metric itself.
function scopedChip(type, d) {
  if (!d.scoped) return "";
  const text = type === "tag" && d.tag_coverage < 1 ? tr("v2.tagCoverage", {percent:Math.floor(d.tag_coverage * 100)})
    : type === "night" && d.availability?.night_owl === "partial" ? tr("v2.partialClock") : "";
  return text && `<span class="chip-few rise" style="--i:6">${esc(text)}</span>`;
}
// Cards whose content differs from the device report. The rest share card().
function scopedCard(type, d, {aria, few, head, R, title}) {
  const {plays, distinct_singers:singers, distinct_songs:songs, sessions, unnamed_plays:unnamed} = d.totals;
  const counted = (n, key) => fmt(n) + " " + unit(key, n);
  // Old records name no session: with others the count is partial, alone there is none.
  const noSessions = d.availability?.sessions === "unavailable";
  const partly = text => d.availability?.sessions === "partial" ? tr("v2.partialCount", {text}) : text;
  const unnamedText = unnamed ? R(3, `<span class="anon">${esc(unit("unnamedCount", unnamed, {count:fmt(unnamed)}))}</span>`) : "";
  switch (type) {
    case "intro": {
      const facts = [counted(singers, "singers"), counted(songs, "unique")];
      if (noSessions) facts.push(tr("account.noSessions"));
      else if (sessions != null) facts.push(partly(counted(sessions, "sessions")));
      return `<article class="sc sc--intro" ${aria}><div class="sc-deco" style="color:#fff">${rings(40, -20, 320)}${rings(-30, 55, 240, .12)}${sparkle()}</div>
        <div class="sc-inner is-middle"><div>
          ${head(tr("eb"), title, periodText(d))}
          ${R(2, `<p class="sc-p">${esc(tr("introLead"))}</p>`)}
          <div class="big rise" style="--i:2">${num(plays)}<span class="u">${esc(unit("reqUnit", plays))}</span></div>
          ${R(3, `<p class="sc-p">${esc(facts.join(" · "))}</p>`)}
          ${unnamedText}${few}
        </div></div></article>`;
    }
    case "board": {
      const row = (rank, name, count, meta) => `<li><span class="k">${esc(rank)}</span><span class="tt">${esc(name)}</span><span class="c">${esc(count)}</span>${meta.length ? `<span class="m">${esc(meta.join(" · "))}</span>` : ""}</li>`;
      const list = (k, heading, rows) => rows.length ? `<section class="board rise" style="--i:${k}"><h4 class="board-h">${esc(heading)}</h4><ol class="board-list">${rows.join("")}</ol></section>` : "";
      const topSongs = d.top_songs.slice(0, 5).map(s => row(s.rank, s.title, counted(s.count, "times"), [
        tr("v2.lastSung", {date:dateText(s.last_played_at, d, {month:"short", day:"numeric"})}),
        ...(s.top_singer ? [tr("topSinger", {name:s.top_singer})] : [])]));
      const topSingers = d.karaoke_king.slice(0, 5).map(u => row(u.rank, u.singer, counted(u.count, "kingUnit"), [
        counted(u.distinct_songs, "unique"),
        ...(u.favorite_song ? [tr("kingFav", {song:u.favorite_song.title, count:fmt(u.favorite_song.count)})] : []),
        tr("kingShare", {percent:Math.round(u.share * 100)})]));
      return `<article class="sc sc--board" ${aria}><div class="sc-inner">
          ${head(tr("v2.boardEb"), title)}
          ${list(1, tr("songT"), topSongs)}
          ${list(2, tr("kingT"), topSingers)}
        </div></article>`;
    }
    case "summary": {
      const song = d.top_songs[0], tag = d.tag_unavailable ? null : d.top_tags[0], owl = d.night_owl, king = d.karaoke_king[0];
      const tile = (kind, label, value, meta) => `<div class="sum-tile ${kind}"><span class="l">${esc(label)}</span><span class="v">${esc(value)}</span><span class="m">${esc(meta)}</span></div>`;
      const none = (label, reason) => reason ? tile("t-none", label, tr("v2.unavailable"), tr(reason)) : tile("t-none", label, tr("none"), "—");
      const noTag = d.availability?.top_tags === "no_catalog" ? "v2.noCatalog" : d.tag_unavailable ? "v2.lowTagCoverage" : "";
      const noClock = {missing_clock:"v2.missingClock", partial:"v2.partialClock"}[d.availability?.night_owl];
      const metrics = [[plays, "stPlays"], [songs, "stSongs"], [singers, "stSingers"]].map(([n, key]) => [num(n, "metric"), tr(key)]);
      if (noSessions) metrics.push([`<b class="none">${esc(tr("account.noCount"))}</b>`, tr("stSessions")]);
      else if (sessions != null) metrics.push([num(sessions, "metric"), partly(tr("stSessions"))]);
      return `<article class="sc sc--summary" ${aria}><div class="sc-inner">
          ${head(tr("sumEb"), title)}
          <div class="sum-grid rise" style="--i:1">
            ${tile("t-song", tr("songT"), song.title, counted(song.count, "times"))}
            ${tag ? tile("t-tag", tr("tagT"), "#" + tag.tag, Math.round(tag.count / tagPlays(d) * 100) + "%") : none(tr("tagT"), noTag)}
            ${owl ? tile("t-night", scopedTitle("night", d), owl.singer, owl.latest_local_time) : none(tr("nightT"), noClock)}
            ${king ? tile("t-king", tr("kingT"), king.singer, counted(king.count, "kingUnit")) : none(tr("kingT"))}
          </div>
          <div class="sum-stats rise" data-metrics="${metrics.length}" style="--i:2">${metrics.map(([value, label]) => `<div>${value}<span>${esc(label)}</span></div>`).join("")}</div>
          ${unnamedText}${few}
          <button type="button" class="btn44 rise" style="--i:3" data-act="replay">${esc(tr("replay"))}</button>
        </div></article>`;
    }
    case "empty": {
      const kind = emptyKind(d), month = kind === "month";
      return `<article class="sc sc--empty" ${aria}><div class="sc-inner is-middle"><div>
          ${micArt}
          ${R(1, `<h3 class="sc-h">${esc(title)}</h3>`)}
          ${R(2, `<p class="sc-p">${esc(tr({waiting:"v2.waitB", kept:"v2.window", hidden:"account.deleting", month:"emptyMB", none:"emptyB"}[kind]))}</p>`)}
          ${month ? `<button type="button" class="btn44 primary rise" style="--i:3" data-act="to-all">${esc(tr("toAll"))}</button>` : ""}
        </div></div></article>`;
    }
    default: return "";
  }
}
function card(type, i, n, d, range, allHasPlays) {
  const monthlyEmpty = type === "empty" && range === "30d" && allHasPlays;
  const titleFor = scopedTitle(type, d) || { intro: range === "all" ? tr("introAll") : tr("introMonth"), song: tr("songT"), tag: tr("tagT"), night: tr("nightT"), king: tr("kingT"), summary: range === "all" ? tr("sumAll") : tr("sumMonth"), empty: monthlyEmpty ? tr("emptyMT") : tr("emptyT") }[type];
  const aria = `data-card="${type}" aria-roledescription="slide" role="group" aria-label="${esc(((i + 1) + " / " + n) + " · " + titleFor)}"`;
  const few = d.totals.plays > 0 && d.totals.plays < 5 ? `<span class="chip-few rise" style="--i:6">${esc(tr("few"))}</span>${scopedChip(type, d)}` : scopedChip(type, d);
  const R = (k, html) => `<div class="rise" style="--i:${k}">${html}</div>`;
  const head = (eb, h, when = "") => `<div class="head-block rise" style="--i:0"><p class="sc-eb">${esc(eb)}${when ? ` · <span class="sc-when">${esc(when)}</span>` : ""}</p><h3 class="sc-h">${esc(h)}</h3></div>`;
  const scoped = d.scoped && scopedCard(type, d, {aria, few, head, R, title:titleFor});
  if (scoped) return scoped;
  switch (type) {
    case "intro": {
      const sub = periodText(d);
      return `<article class="sc sc--intro" ${aria}><div class="sc-deco" style="color:#fff">${rings(40, -20, 320)}${rings(-30, 55, 240, .12)}${sparkle()}</div>
        <div class="sc-inner" style="align-content:safe center;min-height:100%">
          ${head(tr("eb"), titleFor, sub)}
          ${R(2, `<p class="sc-p">${esc(tr("introLead"))}</p>`)}
          <div class="big rise" style="--i:2">${num(d.totals.plays)}<span class="u">${esc(unit("reqUnit", d.totals.plays))}</span></div>
          ${R(3, `<p class="sc-p sc-counts"><span>${fmt(d.totals.distinct_singers)} ${esc(unit("singers", d.totals.distinct_singers))} ·</span> <span>${fmt(d.totals.distinct_songs)} ${esc(unit("unique", d.totals.distinct_songs))} ·</span> <span>${d.totals.sessions == null ? esc(tr("account.noSessions")) : `${fmt(d.totals.sessions)} ${esc(unit("sessions", d.totals.sessions))}`}</span></p>`)}
          ${few}
        </div></article>`;
    }
    case "song": {
      const s = d.top_songs[0];
      const runners = d.top_songs.slice(1, 3);
      return `<article class="sc sc--song" ${aria}><div class="sc-deco" style="color:#fff">${rings(55, -15, 260, .14)}${sparkle()}</div>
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
      const top = d.top_tags[0], base = tagPlays(d), pct = Math.round(top.count / base * 100);
      return `<article class="sc sc--tag" ${aria}><div class="sc-deco" style="color:#fff">${rings(50, 50, 300, .12)}${sparkle()}</div>
        <div class="sc-inner">
          ${head(tr("tagEb"), titleFor)}
          <div class="tag-hero pop" style="--i:1">${esc(top.tag)}</div>
          ${R(2, `<p class="sc-p">${esc(tr(base < d.totals.plays ? "tagOfBilibili" : "tagOf"))}</p>`)}
          <div class="big rise" style="--i:3">${num(pct)}<span class="u">%</span></div>
          ${R(3, `<p class="sc-p">${esc(unit("tagCount", top.count, {count:fmt(top.count)}))}</p>`)}
          <ul class="tag-bars rise" style="--i:4">${d.top_tags.slice(0, 5).map((g, k) => { const p = Math.round(g.count / base * 100); return `<li><span class="nm">${esc(g.tag)}</span><span class="track"><span class="bar-fill" style="--i:${k};width:${Math.max(4, p / (top.count / base * 100) * 100)}%"></span></span><span class="pc">${p}%</span></li>`; }).join("")}</ul>
          ${few}
        </div></article>`;
    }
    case "night": {
      const n = d.night_owl, [h, m] = n.latest_local_time.split(":").map(Number), left = (5 * 60) - (h * 60 + m), deep = h < 5;
      return `<article class="sc sc--night" ${aria}><div class="sc-inner">
          ${head(tr("nightEb"), deep || d.scoped ? titleFor : tr("nightLateT"))}
          <div class="night-sky" aria-hidden="true">${moon}${sparkle(4, 10, 10)}${sparkle(8, 82, 7, 700)}${sparkle(90, 84, 9, 1500)}</div>
          ${clockSVG(n.latest_local_time)}
          ${R(2, `<p class="night-user">${esc(n.singer)}</p>`)}
          <div class="big night-time rise" style="--i:3"><span class="n">${esc(n.latest_local_time)}</span></div>
          ${R(4, `<p class="sc-p"><b style="color:#fff">${esc(deep ? tr("nightCap", {count:left}) : tr(d.scoped ? "v2.lastEndCap" : "nightLateCap"))}</b><span class="night-song"><span>${esc(tr("nightSong", {date:dateText(n.latest_at, d, {month:"short", day:"numeric"}), song:n.song.title}))}</span>${n.late_night_count > 0 ? `<span>${esc(unit("nightCount", n.late_night_count, {count: fmt(n.late_night_count)}))}</span>` : ""}</span></p>`)}
          ${few}
        </div></article>`;
    }
    case "king": {
      const u = d.karaoke_king;
      const pod = [u[1], u[0], u[2]].map((x, k) => { const cls = ["p2", "p1", "p3"][k]; return x ? `<div class="${cls}" role="listitem"><span>${esc(x.singer)}</span><i style="--i:${k}">${["2", "1", "3"][k]}</i></div>` : `<div class="${cls}" aria-hidden="true"><span>&nbsp;</span><i style="--i:${k};opacity:.35"></i></div>`; }).join("");
      return `<article class="sc sc--king" ${aria}><div class="sc-deco" style="color:#fff">${rings(-20, -20, 280, .35)}${sparkle()}</div>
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
            ${g ? tile("t-tag", tr("tagT"), "#" + g.tag, Math.round(g.count / tagPlays(d) * 100) + "%") : tile("t-none", tr("tagT"), tr("none"), "—")}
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
  // The posters show one winner each; the board lists both top fives.
  if (data.scoped && (data.top_songs.length > 1 || data.karaoke_king.length > 1)) types.push("board");
  return [...types,"summary"];
}

// Every place of the cards that holds a song's name, alone or in a sentence.
const NAMES = ".song-title,.tt,.v,.board-list .m,.king-fav,.night-song";
// The songs whose names the cards show, the one with the cover first.
const shownSongs = d => [...d.top_songs.slice(0, d.scoped ? 5 : 3), ...d.karaoke_king.slice(0, d.scoped ? 5 : 1).map(row => row.favorite_song), d.night_owl?.song].filter(Boolean);
// While these are the account's status there is none to speak of. An expired
// sign-in is not among them: it keeps its place and its reason.
const NO_ACCOUNT = ["signedOut", "unconfigured"];

// access(): the caller's capabilities.stats_v2, or nothing while the Host has
// not enabled scoped statistics; the device report then stays as it was.
// history(): Host only, its capabilities.account_history. While scoped statistics
// are off it adds the account's own records beside the device report; there is no
// session scope, and access() always goes first.
// refresh(): Host only, fetches its snapshot after a read that was a step behind.
// accountStatus(): Host only, its own account sync status.
// recordsStatus(): Host only, what its account's scoped statistics wait for.
// sendWait(): Host only, why new songs wait on this device: [text name, values], or null.
// songDisplay(): Host only, asks for names and covers that a summary did not have.
// bindInfo(region), closeInfo(): the client's shared help button.
function install({t, request, songDisplay, bindInfo, closeInfo, workspace, modal, access = () => null, history = () => null, refresh = async () => {}, accountStatus = () => null, recordsStatus = () => null, sendWait = () => null}) {
  const entry = document.getElementById("history-stats-button");
  if (!entry) return;
  translate = t;
  const panel = document.createElement("dialog");
  panel.id = "play-stats";
  panel.setAttribute("aria-labelledby","stats-title");
  panel.innerHTML = `<header class="stats-head"><div class="stats-title-row selection-modal-head"><div class="t">
    <div class="stats-title-line"><h2 class="stats-title" id="stats-title" data-key="title"></h2></div>
    <div class="stats-meta"><span class="scope-chip is-static"><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg><span data-key="scopeDevice"></span></span><p class="stats-sub"></p></div></div>
    <button class="banner-close icon-close" type="button" data-act="close"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg></button></div>
    <div class="seg" role="group"><button type="button" data-range="all" data-key="all"></button><button type="button" data-range="30d" data-key="month"></button></div>
    </header><div class="stats-body"></div>`;
  const body = panel.querySelector(".stats-body");
  const remotePhone = workspace ? null : matchMedia("(max-width: 700px), (max-height: 480px)");
  const phoneMode = () => remotePhone ? remotePhone.matches : document.documentElement.dataset.hostLayout === "portrait";
  let active = "intro", range = "all", data = null, allHasPlays = false, pending = null, failed = false;
  let observer, layoutObserver, rangeSwipe, frame, generation = 0;
  let phone = false, dirty = false, exitTimer = null;
  // Scoped statistics only. status replaces the cards; notice explains why an
  // account view fell back. The Host falls back to its device report, which keeps
  // its own request, cards and timing; a Remote has no device scope.
  const base = workspace ? "device" : "session";
  // kind names the capability behind the open sheet: "", "scoped" or "history".
  let v2 = false, kind = "", scope = "session", singer = "", profiles = [], status = "", notice = "";
  let seen = "", revision = "", denied = "", held = false, retryTimer, refreshTimer = null, retries = 0, restoring = true;
  // The data revision that the last read asked for.
  let read = null;
  // slow: the shown cards have waited about a second for their successors.
  // refused: outdated account reads in a row. deletions: this page's own requests
  // that are deleting account records.
  let slowTimer = null, slow = false, refused = 0, deletions = 0;
  // naming: the running question for song names. told: songs that the Host has
  // answered for good, by a name or by none; not asked about again before the
  // sheet is reopened or its account leaves.
  // openNames: when a song that the Host still looks up may be asked about again.
  // refusedNames: lists that the Host has refused; the same one is never sent again.
  // namesFor: the access mark that these and an end of the questions belong to.
  // askedAt: when the last question was sent, whoever it was for.
  let naming = null, told = new Set(), openNames = new Map(), refusedNames = new Set(), namesFor = null, namesOff = false, namesReread = false, askedAt = -Infinity;
  // marked: this Host has marked its data before, so missing marks are no older
  // Host. confirmed: a snapshot of the current connection has arrived.
  let marked = false, confirmed = true;
  // follow: the Host's sheet was opened before its account could be read, and the
  // reader has not chosen, slid or scrolled anything since. The account then takes
  // its place, once per opening. An account that the sheet had to leave while its
  // records are deleted returns alike, but only to the sign-in it was left in:
  // follow then names that one. signIn: the present one, by Host and generation.
  // owner: the one whose account was last shown.
  // arrived: the account has come by itself, and a screen reader is told.
  // press: a pointer that is down on the cards.
  let follow = false, signIn = "", owner = "", arrived = false, press = null, waitShown = "";
  const counting = new Set();
  const rangeGroup = panel.querySelector(".seg");
  let controls = null, notes = null, profileSelect = null, arrival = null, info = null, infoText = null;
  if (bindInfo) {
    const line = panel.querySelector(".stats-title-line");
    const [region, wrap, button, bubble] = workspace ? ["cache-contextual-info-region", "cache-advanced-info", "cache-advanced-info-button", "cache-advanced-tooltip"]
      : ["remote-contextual-info-region", "info-trigger-wrap", "remote-info-button", "remote-tooltip-bubble"];
    info = document.createElement("span");
    info.className = wrap;
    info.hidden = true;
    info.innerHTML = `<button type="button" class="${button}" aria-expanded="false" aria-describedby="stats-info"><span class="contextual-info-glyph" aria-hidden="true">i</span></button>
      <span id="stats-info" class="${bubble}" role="tooltip" popover="manual"></span>`;
    line.classList.add(region);
    line.append(info);
    infoText = info.lastElementChild;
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
    marked = marked || [previous, next].some(value => mark(value?.capabilities?.stats_v2?.session_revision));
    if (previous && previous.state_epoch !== next.state_epoch) namesFor = null;
    signIn = JSON.stringify([next.state_epoch, next.user_sync?.generation]);
    if (!panel.open) return;
    const old = previous?.session_played || [], rows = next.session_played || [];
    // Compare complete lists as before. If either LAN snapshot contains
    // only the rating window, it can hide a new play or shrink on its own.
    const before = mark(previous?.played_stats_revision), after = mark(next.played_stats_revision);
    const canCompare = before !== null && after !== null;
    const wasLimited = Boolean(previous?.played_export_preview), limited = Boolean(next.played_export_preview);
    const useMark = !v2 && canCompare && (wasLimited || limited);
    const changed = Boolean(previous) && (previous.state_epoch !== next.state_epoch ||
      previous.session_generation !== next.session_generation ||
      (useMark ? before !== after : old.length !== rows.length ||
        rows.some((row, i) => row.item_id !== old[i].item_id || row.threshold_reached !== old[i].threshold_reached ||
          // A scoped performance counts once it has ended.
          (v2 && scope !== "device" && (row.ended_at ?? null) !== (old[i].ended_at ?? null)))));
    // Only restricted LAN snapshots have a preview. Cancel the old request
    // before committing a changed grant, including a sheet already leaving.
    const visibilityChanged = wasLimited !== limited && canCompare && before !== after && (!v2 || scope === "session");
    if (visibilityChanged) {
      if (exitTimer !== null) { finishClose(restoring); return; }
      cancelPendingLoad();
      data = null;
      allHasPlays = failed = false;
      if (v2) { status = "changing"; paint(); }
    }
    // Cards and replies of another Host or an earlier session are gone at once.
    const replaced = Boolean(previous) && previous.state_epoch !== next.state_epoch;
    const ended = v2 && (visibilityChanged || (changed && (replaced ||
      (scope === "session" && previous.session_generation !== next.session_generation))));
    // The caller commits the snapshot after this returns.
    if (v2) queueMicrotask(() => followSnapshot(ended, changed, replaced));
    else {
      queueMicrotask(accessChanged);
      if (!changed || exitTimer !== null) return;
      if (pending) dirty = true; else load(range, !visibilityChanged);
    }
  };
  function followSnapshot(ended, changed, replaced) {
    const current = generation;
    if (waitText() !== waitShown && exitTimer === null) header();
    if (replaced && v2 && panel.open) {
      // Revisions of another Host are not comparable, even when they are equal.
      if (exitTimer !== null) { finishClose(restoring); return; }
      forgetAccount();
      denied = "";
    }
    accessChanged();
    // An access change in the same snapshot already reads again.
    if (generation !== current || !v2 || !panel.open || exitTimer !== null) return;
    if (ended) {
      if (held) { data = null; status = "disconnected"; paint(); } else loadScoped(false, "changing");
      return;
    }
    const now = dataRevision();
    // Records that are being deleted leave at once. Other changes, such as a
    // finished song, keep the cards until their successors have been read.
    if (kind === "history" && scope === "account" && !held && now !== null && now !== read && (capability().status === "deleting" || capability().delete_pending === true)) {
      forgetAccount();
      loadScoped();
      return;
    }
    if (!held && (now === null ? changed : now !== read)) refreshSoon();
  }
  // Opaque marks of what this view would show: only equality means anything. A
  // Host without them is followed through its played rows instead.
  function dataRevision() {
    const value = capability();
    if (scope === "device") return null;
    return mark(scope === "account" ? value?.account_revision : value?.session_revision);
  }
  // Changed marks close together share one read; a change during a read follows
  // it. Reads that keep coming too late wait longer each time.
  function refreshSoon() {
    if (pending) { dirty = true; return; }
    if (refreshTimer) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = null;
      if (v2 && panel.open && exitTimer === null && !held) loadScoped(true, status);
    }, dataRevision() === null ? 0 : Math.min(8000, 200 * 2 ** retries));
  }
  function capability() {
    const value = access(), own = workspace && history();
    if (value?.session === true && typeof value.access_revision === "string") return value;
    return own && own.session !== true && typeof own.access_revision === "string" && !NO_ACCOUNT.includes(own.status) ? own : null;
  }
  // Host only: what it says of the sign-in, whichever statistics it offers.
  // The account sync calls an expired one signed out.
  const signStatus = () => kindNow() !== "scoped" ? history()?.status : recordsStatus() === "expired" ? "expired" : accountStatus();
  // A grant goes before the word on the sign-in.
  const noAccount = () => Boolean(workspace) && NO_ACCOUNT.includes(signStatus()) && !accountGranted(capability());
  const kindNow = () => { const value = capability(); return !value ? "" : value.session === true ? "scoped" : "history"; };
  const mark = value => typeof value === "string" && value ? value : null;
  // A Host that marks its data grants no account without both marks; one that
  // is present but malformed counts as missing.
  const accountGranted = value => value?.account === true
    && (marked || value.session !== true || "session_revision" in value || "account_revision" in value
      ? Boolean(mark(value.account_revision) && (value.session !== true || mark(value.session_revision))) : true);
  const accountVisible = () => !held && confirmed && accountGranted(capability()) && denied !== capability().access_revision;
  const waitText = () => { const wait = sendWait(); return wait ? tr("v2." + wait[0], wait[1]) : ""; };
  // Why the Host's account cannot be read, as far as the Host has said: a sentence
  // of its own, and a few words for the line on a phone. Syncing that somebody has
  // turned off is no trouble and has no such line.
  function reason() {
    const own = kindNow() === "history", part = own && capability().delete_pending === true;
    const sync = signStatus(), records = own ? "" : recordsStatus();
    if (sync === "expired") return [tr("account.whyExpired"), tr("account.expired")];
    if (sync === "disabled") return [tr("account.whyOff")];
    if (sync === "conflict") return [tr("account.whyConflict"), tr("account.conflict")];
    if (records === "blocked") return [tr("v2.deleteBlocked", {section:t("userSync.title"), action:t("userSync.restore")}), tr("v2.blocked")];
    // The deletion that hides the account may have to wait until tomorrow.
    if (records === "deleting" && (sendWait() || [])[0] === "pausedDeleting") return [waitText(), waitText()];
    // Records of one person or of the whole account: scoped statistics do not say.
    if (sync === "deleting" || records === "deleting") return [tr(part ? "account.whyDeleting" : "account.whyClearing"), tr(part ? "account.deleting" : "account.deletingAll")];
    if (sync === "pending") return [tr("account.whyRestoring"), tr("account.restoring")];
    // An upgraded library at an address that is not known to take its records: they wait here.
    if (own && sync === "unsupported") return [t("userSync.unsupported"), tr("account.unsupported")];
    if (own && sync === "retry") return [tr("account.whyOffline"), tr("account.cannotSync")];
    return [tr("account.unavailable")];
  }
  // A Remote learns no reason. Without a sign-in nothing fell back.
  const fellBack = () => noAccount() ? "" : "fallback";
  // Data revisions are not part of it: they never change what may be shown.
  const signature = () => JSON.stringify([kindNow(), capability()?.access_revision, accountGranted(capability()), confirmed, workspace ? [noAccount(), reason()] : ""]);
  function settled() { clearTimeout(slowTimer); slowTimer = null; slow = false; }
  function forgetAccount() {
    settled(); stopNaming(); told.clear();
    profiles = []; singer = "";
    if (profileSelect) { profileSelect.textContent = ""; delete profileSelect.dataset.options; }
    if (scope !== "account") return;
    data = null;
    // An unfinished or suppressed swipe and queued frames hold the old cards.
    rangeSwipe?.cancel();
    cancelAnimationFrame(frame);
    clearTimeout(hintTimer);
    for (const id of counting) cancelAnimationFrame(id);
    counting.clear();
  }
  function resetScoped() {
    forgetAccount();
    settled();
    namesOff = namesReread = false;
    scope = base; status = notice = revision = denied = ""; retries = refused = 0; arrived = false;
    clearTimeout(retryTimer);
    if (notes) notes.textContent = "";
  }
  function mountScoped(on) {
    if (on === Boolean(controls)) return;
    const owner = document.activeElement;
    swapControls(on);
    // A period button moves with its focus. Another control that left hands it on.
    if (rangeGroup.contains(owner)) owner.focus({preventScroll:true});
    else if (owner && !owner.isConnected) panel.querySelector(".icon-close").focus({preventScroll:true});
  }
  function swapControls(on) {
    panel.toggleAttribute("data-scoped", on);
    const chip = panel.querySelector(".scope-chip");
    if (!on) {
      controls.replaceWith(rangeGroup); notes.remove(); arrival.remove();
      controls = notes = profileSelect = arrival = null;
      rangeGroup.hidden = chip.hidden = false;
      panel.removeAttribute("data-choice");
      for (const btn of rangeGroup.children) btn.removeAttribute("aria-disabled");
      chip.querySelector("[data-key]").dataset.key = "scopeDevice";
      return;
    }
    controls = document.createElement("div");
    controls.className = "stats-controls";
    rangeGroup.replaceWith(controls);
    controls.innerHTML = `<div class="seg" role="group" data-scopes>${(workspace ? ["account", "session", "device"] : ["session", "account"]).map(id => `<button type="button" data-scope="${id}"></button>`).join("")}</div>`;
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
    chip.querySelector("[data-key]").dataset.key = "v2.session";
    chip.removeAttribute("title");
  }
  function openView() {
    const inside = panel.contains(document.activeElement);
    marked = marked || Boolean(mark(capability()?.session_revision));
    cancelPendingLoad();
    kind = kindNow(); v2 = Boolean(kind);
    seen = signature();
    resetScoped();
    mountScoped(v2);
    if (!v2) load("all"); else openScoped();
    if (inside && !panel.contains(document.activeElement)) panel.querySelector(".icon-close").focus({preventScroll:true});
  }
  function openScoped() {
    revision = capability().access_revision;
    range = "all";
    // The Host opens on its account, or else on its device report; a Remote
    // always opens on this session.
    if (workspace) {
      if (accountVisible()) { scope = "account"; follow = false; }
      else notice = fellBack();
    }
    loadScoped();
  }
  function leaveAccount() {
    forgetAccount();
    scope = base; range = "all"; active = "intro"; notice = fellBack(); retries = 0; arrived = false;
    loadScoped();
  }
  // Never under a finger, and not while this page deletes from the account.
  function followAccount() {
    // Another sign-in, or none, ends the wait for good. Revisions do not tell:
    // a deletion changes them too.
    if (typeof follow === "string" && (follow !== signIn || ["signedOut", "conflict"].includes(accountStatus()))) follow = false;
    if (!follow || !accountVisible()) return false;
    if (press) follow = false;
    if (!follow || deletions) return false;
    choose({scope:"account"}, true);
    return true;
  }
  // Access follows committed snapshots. Anything of the previous account goes
  // before the next read starts, including a sheet that is still closing.
  function accessChanged() {
    const mark = signature();
    if (mark === seen || !panel.open) return;
    seen = mark;
    if (exitTimer !== null) { if (v2) finishClose(restoring); return; }
    const now = capability();
    if (kindNow() !== kind) {
      // The device report goes on under the controls that come with a sign-in and
      // leave with it.
      if (scope !== "device" || !data || kind === "scoped" || kindNow() === "scoped") { openView(); return; }
      kind = kindNow(); v2 = Boolean(kind); notice = "";
      mountScoped(v2);
    }
    if (!now) { header(); return; }
    const revised = now.access_revision !== revision;
    revision = now.access_revision;
    if (scope === "account") {
      if (noAccount()) { leaveAccount(); return; }
      // The reader asked for the account by name: the reason stays in its place.
      if (status === "reason") { retries = 0; loadScoped(); return; }
      if (!accountVisible()) {
        follow = Boolean(workspace) && ["deleting", "blocked"].includes(recordsStatus()) && owner === signIn && owner;
        leaveAccount(); return;
      }
      if (!revised) { header(); return; }
      // After an outdated read the account's own history goes on without a word.
      const silent = refused === 1 && !status;
      forgetAccount();
      retries = 0;
      loadScoped(false, silent ? "" : "changing");
      return;
    }
    if (followAccount()) return;
    if (accountVisible()) notice = "";
    else if (workspace) notice = fellBack();
    if (status) loadScoped(); else header();
  }
  onConnection = connected => {
    if (held === !connected) return;
    held = !connected;
    if (held) confirmed = false;
    seen = signature();
    if (!v2 || !panel.open) return;
    if (exitTimer !== null) { finishClose(restoring); return; }
    if (connected) { loadScoped(Boolean(data)); return; }
    cancelPendingLoad();
    const account = scope === "account";
    forgetAccount();
    notice = "";
    if (account) { scope = base; range = "all"; active = "intro"; arrived = false; }
    if (!data) status = "disconnected";
    if (data) header(); else paint();
  };
  // A new connection may first repeat what the old one knew. The account waits
  // for the Host's own word; everything else follows the connection.
  onConfirm = fresh => {
    if (confirmed === fresh) return;
    confirmed = fresh;
    if (v2) accessChanged();
  };
  onDispose = () => { if (v2 && panel.open) finishClose(false); };
  const scopeName = id => tr({account:"account.scope", session:"v2.session", device:"scopeDevice"}[id]);
  // lines stand above the cards, help behind the title's button. The desktop has
  // the room to say everything; a phone keeps only what the reader must know.
  function noteLines() {
    const now = [], facts = [], limits = [], help = [];
    const [long, short] = notice && scope === "device" ? reason() : [], why = long ? tr("account.fallback") + " · " + long : "";
    if (slow && data) now.push(tr("loading"));
    if (held && data) now.push(tr("v2.disconnectedNote"));
    if (notice && scope === "session") now.push(tr("v2.fallback"));
    const {coverage = {}, sync = {}, legacy = {}} = scope !== "device" && data || {}, account = scope === "account" && data;
    let offline = "", deleting = "";
    if (scope === "session" && coverage.partial_since_upgrade) limits.push(tr("v2.partialSession"));
    if (account) {
      const scoped = data.scoped, month = data.range === "30d";
      if (sync.as_of != null) facts.push(tr("account.asOf", {time:dateText(sync.as_of, data, {dateStyle:"medium", timeStyle:"short"})}));
      else if (scoped) facts.push(tr("v2.neverSynced"));
      // Old records may not have been sent, so a total with them is not "synced".
      if (scoped && (sync.as_of != null || legacy.songs > 0) && data.lifetime?.confirmed_plays != null) {
        facts.push(tr(legacy.songs > 0 ? "v2.total" : "v2.confirmed", {n:fmt(data.lifetime.confirmed_plays)}));
      }
      if (sync.pending > 0) facts.push(tr("account.pending", {n:fmt(sync.pending)}));
      // Its own history and old records also hold plays that are still to be sent.
      if (sync.offline) offline = tr(!phone && scoped && sync.as_of != null && !(legacy.songs > 0) ? "v2.offline" : "account.cannotSync");
      if (data.legacy_delete_pending) deleting = tr("account.deleting");
      if (!scoped) { if (legacy.capped) limits.push(tr("account.capped")); }
      else {
        if (coverage.partial_since_upgrade) limits.push(tr("v2.partialAccount"));
        // Host only; both numbers are plays and already part of the totals.
        const old = month ? legacy.songs_in_range : legacy.songs;
        const older = [old > 0 && tr(month ? "v2.legacyMonth" : "v2.legacy", {n:fmt(old)}), legacy.capped && tr("v2.legacyCapped")].filter(Boolean);
        if (older.length) limits.push(older.join(" · "));
        if (month && coverage.partial_30d) limits.push(tr("v2.incomplete") + " · " + tr("v2.window"));
        else if (!month && coverage.trimmed) limits.push(tr("v2.window"));
      }
    }
    if (noAccount() && signStatus() === "signedOut") help.push(["", tr("account.signIn")]);
    // Beside the account, or while a deletion hides it, unless the reason says it.
    waitShown = waitText();
    const waits = waitShown !== long && (scope === "account" || (long && recordsStatus() === "deleting")) ? waitShown : "";
    const states = [offline, waits, deleting].filter(Boolean);
    if (!phone || !info) return {help, lines:[...now, ...(why ? [why] : []), ...(account ? [[tr("account.only"), ...facts].join(" · ")] : []), offline, waits, ...limits, deleting].filter(Boolean)};
    const about = {account:"account.only", session:"v2.sessionOnly", device:"scopeStaticTip"};
    const names = controls.hidden ? [] : [...controls.querySelectorAll("[data-scope]:not([hidden])")].map(btn => [scopeName(btn.dataset.scope), tr(about[btn.dataset.scope])]);
    return {lines:[...now, ...(short ? [short] : []), ...states], help:[...names, ...[...facts, ...limits, why].filter(Boolean).map(text => ["", text]), ...help]};
  }
  // Scopes are named in bold; everything else is a sentence of its own.
  function setHelp(rows) {
    if (!info) return;
    const colon = document.documentElement.lang === "en" ? ": " : "：", key = JSON.stringify(rows);
    info.hidden = !rows.length;
    info.querySelector("button").setAttribute("aria-label",t("common.moreInfo"));
    if (info.dataset.rows === key) return;
    info.dataset.rows = key;
    infoText.replaceChildren(...rows.map(([name, text]) => {
      const item = Object.assign(document.createElement("span"), {className:"help-item"});
      if (name) item.append(Object.assign(document.createElement("strong"), {textContent:name + colon.trimEnd()}), colon.slice(1));
      item.append(text);
      return item;
    }));
  }
  function scopedHeader() {
    // The Host keeps an account that cannot be read, to say why. A Remote has one
    // only while it is shared.
    const own = kind === "history", offered = workspace ? !noAccount() : accountVisible();
    const choice = (workspace || offered) && status !== "upgrade", account = choice && scope === "account" && status !== "reason";
    const scopes = controls.querySelector("[data-scopes]"), when = rangeGroup.parentElement;
    scopes.setAttribute("aria-label",tr("account.scopeLabel"));
    rangeGroup.setAttribute("aria-label",tr("account.rangeLabel"));
    profileSelect.setAttribute("aria-label",tr("account.profileLabel"));
    for (const btn of scopes.children) btn.hidden = btn.dataset.scope === "account" ? !offered : own && btn.dataset.scope === "session";
    // Three scopes share a phone's width, so their names are short.
    const three = scopes.querySelectorAll("[data-scope]:not([hidden])").length > 2;
    for (const btn of scopes.children) btn.textContent = three ? tr({account:"v2.scopeAccount", session:"v2.scopeSession", device:"v2.scopeDevice"}[btn.dataset.scope]) : scopeName(btn.dataset.scope);
    rangeGroup.hidden = !choice || scope === "session" || status === "reason";
    profileSelect.hidden = profileSelect.parentElement.hidden = !account || !profiles.length;
    when.hidden = rangeGroup.hidden && profileSelect.hidden;
    controls.hidden = !choice;
    panel.toggleAttribute("data-choice", choice);
    panel.querySelector(".scope-chip").hidden = choice || status === "upgrade";
    if (!profileSelect.hidden) {
      const options = [["", tr("account.profiles")], ...profiles.map(p => [p.handle, p.label])], mark = JSON.stringify(options);
      if (profileSelect.dataset.options !== mark) {
        profileSelect.replaceChildren(...options.map(([value, label]) => new Option(label, value)));
        profileSelect.dataset.options = mark;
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
    const said = arrived ? tr(three ? "v2.arrived" : "account.arrived") : "", {lines, help} = noteLines();
    setHelp(help);
    if (arrival.textContent !== said) arrival.textContent = said;
    if (lines.join("\n") !== [...notes.children].map(p => p.textContent).join("\n")) {
      notes.replaceChildren(...lines.map(text => Object.assign(document.createElement("p"), {className:"stats-note", textContent:text})));
    }
  }
  // Every state without cards names itself; none of them shows a number.
  function scopedBlank() {
    const loading = !status || status === "changing", failed = status === "failed";
    const text = {changing:"account.changing", accountUnavailable:"account.unavailable", reason:"account.unavailable", unavailable:"v2.statsUnavailable",
      forbidden:"v2.forbidden", changed:"account.changed", invalid:"v2.invalidQuery", upgrade:"v2.upgrade", disconnected:"v2.disconnected"}[status];
    if (loading) body.setAttribute("aria-busy","true"); else body.removeAttribute("aria-busy");
    body.className = "stats-body " + (loading ? "stats-skeleton" : "stats-error") + " stats-state";
    body.innerHTML = `<p ${loading && !text ? 'class="sr-only" ' : ""}role="${failed ? "alert" : "status"}">${esc(failed ? t("error.requestFailed") : status === "reason" && workspace ? reason()[0] : tr(text || "loading"))}</p>`
      + (loading || status === "reason" || status === "upgrade" || status === "disconnected" ? "" : `<button type="button" class="btn44" data-act="retry">${esc(tr("retry"))}</button>`);
  }
  // A control that leaves with its view hands keyboard focus on inside the sheet.
  // Focus on the sheet itself stays: WebKit gives a pressed button none.
  function keepFocus(draw) {
    const owner = document.activeElement, inside = v2 && owner !== panel && panel.contains(owner), deck = inside && owner.matches(".deck");
    draw();
    const now = document.activeElement;
    if (!inside || exitTimer !== null || (now !== panel && panel.contains(now) && now.getClientRects().length)) return;
    const next = deck && body.querySelector(".deck") || [...controls.querySelectorAll('[aria-pressed="true"]')].find(el => el.getClientRects().length);
    (next || panel.querySelector(".icon-close")).focus({preventScroll:true});
  }
  function retryScoped(refresh, base, limit) {
    clearTimeout(retryTimer);
    retryTimer = setTimeout(() => {
      if (v2 && panel.open && exitTimer === null && !pending) loadScoped(refresh, status);
    }, Math.min(limit, base * 2 ** retries++));
  }
  async function loadScoped(refresh = false, state = "") {
    cancelPendingLoad();
    // Nothing is asked of a Host that is away; reconnecting reads again.
    if (held) {
      if (!refresh) data = null;
      status = data ? "" : "disconnected";
      if (data) header(); else paint();
      return;
    }
    // Nothing of an account is shown while this page deletes from it.
    if (scope === "account" && accountVisible()) owner = signIn;
    if (deletions && scope === "account") { data = null; status = "changing"; paint(); return; }
    if (scope === "account" && !accountVisible()) { data = null; status = "reason"; paint(); return; }
    const id = generation, controller = new AbortController(); pending = controller;
    const account = scope === "account", device = scope === "device", want = {scope, range:scope === "session" ? null : range, singer};
    read = dataRevision();
    if (!refresh || !data) data = null;
    status = data ? "" : state;
    if (data) header(); else paint();
    if (data && !device && slowTimer === null && !slow) slowTimer = setTimeout(() => {
      slowTimer = null;
      if (data && v2 && panel.open && exitTimer === null) { slow = true; header(); }
    }, 1000);
    const query = new URLSearchParams(device ? {range} : account ? {scope, range} : {scope});
    if (account && kind === "history") query.set("access_revision",capability().access_revision);
    if (account && singer) query.set("singer",singer);
    let response = null, reply = null;
    try {
      response = await request("/api/stats/summary?" + query, controller.signal);
      reply = await response.json();
    } catch { /* handled below without a guess about the cause */ }
    if (id !== generation) return;
    pending = null;
    const next = reply?.data, now = capability();
    const valid = response?.ok && reply?.ok && (device || next?.schema === 2) && next?.scope === want.scope && next.range === want.range
      && Number.isFinite(next.totals?.plays);
    // The capability may have changed without its snapshot task having run yet.
    if (account && !accountVisible()) { leaveAccount(); return; }
    if (!valid || (account && next.access_revision !== now.access_revision)) {
      refuse(valid ? 409 : response?.status, valid ? "access_changed" : reply?.code, want);
      return;
    }
    // Answered for data that has changed since: a withdrawn profile may still be
    // in it. After several in a row the old cards go too and the reader is told;
    // reads grow rarer.
    if (account && (dataRevision() !== read || (kind === "history" && next.account_revision !== read))) {
      retries++;
      if (retries >= 5) { forgetAccount(); status = "changed"; paint(); }
      else if (!data) { status = "changing"; paint(); }
      else header();
      refreshSoon();
      return;
    }
    // The Host adds what it knows about a song; without a title its BV id names it.
    for (const song of [...(next.top_songs || []), ...(next.karaoke_king || []).map(row => row.favorite_song), next.night_owl?.song]) {
      if (!song) continue;
      for (const key of ["title", "owner_name", "cover_url"]) if (typeof song[key] !== "string") song[key] = "";
      // A title may itself read like a BV id: what is missing is marked, not guessed.
      if (!song.title) { song.title = song.bvid; song.unnamed = true; }
    }
    const again = Boolean(data);
    data = next; status = ""; retries = refused = 0;
    settled();
    if (!device && kind === "scoped") data.scoped = true;
    if (device && range === "all") allHasPlays = data.totals.plays > 0;
    if (account && kind === "history") allHasPlays = data.legacy?.songs > 0;
    if (account) {
      notice = "";
      profiles = (next.profiles || []).filter(p => typeof p?.handle === "string" && p.handle && typeof p.label === "string");
      // The chosen profile was deleted: its filter goes with it.
      if (kind === "history" && singer && !profiles.some(p => p.handle === singer)) { forgetAccount(); loadScoped(); return; }
    }
    paint({again});
    if (dirty) refreshSoon();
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
    if (!songDisplay || !workspace || scope !== "account" || !data) return;
    const account_revision = mark(read), access_revision = mark(capability().access_revision);
    // An older Host marks no account data and knows no such question.
    if (!account_revision || !access_revision) return;
    if (namesFor !== access_revision) { namesFor = access_revision; namesOff = namesReread = false; told.clear(); openNames.clear(); refusedNames.clear(); }
    if (namesOff) return;
    const own = naming = {controller:new AbortController(), timer:null}, shown = data;
    // Every answer, a refusal too, counts only for the marks it was asked with.
    const current = () => naming === own && data === shown && panel.open && exitTimer === null && !held && accountVisible() && capability().access_revision === access_revision && dataRevision() === account_revision;
    const ask = async () => {
      if (!current()) return;
      const left = [...new Set(shownSongs(shown).filter(s => s.unnamed && !told.has(s.bvid)).map(s => s.bvid))];
      if (!left.length) return;
      const now = performance.now(), bvids = left.filter(id => !(openNames.get(id) > now));
      const list = JSON.stringify([access_revision, account_revision, range, singer, [...bvids].sort()]);
      if (refusedNames.has(list)) return;
      // Nobody reads a hidden page, and no two questions are less than a second apart.
      const wait = document.hidden ? 1000 : Math.max(askedAt + 1000, bvids.length ? 0 : Math.min(...left.map(id => openNames.get(id)))) - now;
      if (wait > 0) { own.timer = setTimeout(ask, Math.ceil(wait)); return; }
      askedAt = now;
      let response = null, reply = null;
      try {
        response = await songDisplay({access_revision, account_revision, range, ...(singer ? {singer} : {}), bvids}, own.controller.signal);
        reply = await response.json();
      } catch { /* the BV ids stay */ }
      if (!current()) return;
      const next = reply?.data;
      if (!response?.ok || !reply?.ok || !Array.isArray(next?.songs) || !Array.isArray(next.pending)) {
        if (response?.status === 409) refresh().catch(() => {});
        else if (reply?.code === "account_unavailable") { namesOff = true; refuse(response.status, reply.code, {scope, range, singer}); }
        else if (response?.status === 400) {
          // A song can leave the last 30 days without a new mark: read once more
          // and ask only if the ranking has changed. A second refusal ends it.
          refusedNames.add(list);
          if (namesReread) namesOff = true;
          else { namesReread = true; loadScoped(true); }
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
    const anchor = track?.scrollTop > 0 && [...track.querySelectorAll(".sc,h3,h4,p,li,.big,.cover-wrap,.sum-tile,button")].find(n => n.getBoundingClientRect().top >= edge);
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
  function refuse(http, code, want) {
    const account = want.scope === "account", again = !account && Boolean(data);
    if (code === "access_changed" && workspace && account) {
      // The snapshot is a step behind. A newer one starts the next read itself and
      // ends this generation; an outdated mark is never sent again by itself.
      const id = generation, same = current => {
        if (id !== generation || !panel.open || exitTimer !== null) return;
        // Scoped statistics also refuse for a change that no mark shows. Marks that
        // the Host has just confirmed are read again, a few times and ever later.
        if (current && kind === "scoped" && retries < 6) { retryScoped(false, 250, 8000); return; }
        status = "changed"; paint();
      };
      forgetAccount();
      status = refused++ ? "changing" : "";
      refresh().then(() => same(true), () => same(false));
    } else if (code === "access_changed" && retries < 6) {
      if (account) forgetAccount();
      if (!again) status = "changing";
      retryScoped(again, 250, 8000);
    } else if (code === "stats_forbidden" && account) {
      denied = capability()?.access_revision || "";
      leaveAccount();
      return;
    } else if ((code === "invalid_stats_query" || (kind === "history" && http === 400)) && want.singer) {
      // The filter named a profile that no longer exists.
      forgetAccount();
      loadScoped();
      return;
    } else {
      forgetAccount();
      data = null;
      status = code === "stats_upgrade_required" || http === 426 ? "upgrade"
        : code === "stats_forbidden" ? "forbidden"
        : code === "account_unavailable" ? "accountUnavailable"
        : code === "stats_unavailable" ? "unavailable"
        : code === "access_changed" ? "changed"
        : code === "invalid_stats_query" ? "invalid"
        : held ? "disconnected" : "failed";
      if (status === "accountUnavailable" || status === "unavailable") retryScoped(false, 2000, 30000);
    }
    if (data) header(); else paint();
    if (dirty) refreshSoon();
  }
  function choose(next, itself = false) {
    follow = false; arrived = itself;
    next = {scope, ...next};
    if (exitTimer !== null || (next.scope === "account" && (workspace ? noAccount() : !accountVisible()))) return;
    const same = next.scope === scope && (next.range ?? range) === range && (next.singer ?? singer) === singer;
    if (same && (pending || data)) return;
    if (next.scope !== scope) {
      active = "intro";
      // Leaving the account drops its cards, profile names and filter.
      if (scope === "account") forgetAccount();
      scope = next.scope; range = "all";
    }
    range = next.range ?? range; singer = next.singer ?? singer; notice = ""; retries = refused = 0;
    settled();
    loadScoped();
  }
  // A quick deletion may never be seen in a snapshot, so the page that sends it
  // says when it starts and when it ends, whatever the result.
  onDeleting = active => {
    deletions += active ? 1 : -1;
    if (!v2 || !panel.open || exitTimer !== null || (scope !== "account" && (active || !follow))) return;
    if (active) { forgetAccount(); loadScoped(); return; }
    if (deletions) return;
    // The sheet has left the account meanwhile, and the snapshot that would
    // bring it back may already have come.
    if (scope !== "account") {
      const back = () => { if (v2 && panel.open && exitTimer === null && scope !== "account") followAccount(); };
      refresh().then(back, back);
      return;
    }
    // A newer snapshot starts the next read itself and ends this generation.
    const id = generation, next = () => {
      if (id === generation && panel.open && exitTimer === null && scope === "account") loadScoped(false, "changing");
    };
    refresh().then(next, next);
  };
  function scopedClick(btn) {
    if (btn.dataset.scope) choose({scope:btn.dataset.scope});
    else if (btn.dataset.range) choose({range:btn.dataset.range});
    else if (btn.dataset.act === "to-all") choose({range:"all"});
    else if (btn.dataset.act === "retry") { retries = 0; loadScoped(); }
    else return false;
    return true;
  }
  function header() {
    panel.querySelectorAll("[data-key]").forEach(el => {el.textContent = tr(el.dataset.key);});
    if (!v2) {
      rangeGroup.setAttribute("aria-label",tr("title"));
      panel.querySelector(".scope-chip").title = tr("scopeStaticTip");
    }
    panel.querySelector(".icon-close").setAttribute("aria-label",tr("close"));
    panel.querySelector(".stats-sub").textContent = periodText(data);
    if (v2) { scopedHeader(); return; }
    setHelp(signStatus() === "signedOut" && workspace ? [["", tr("account.signIn")]] : []);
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
    clearTimeout(retryTimer);
    clearTimeout(refreshTimer);
    refreshTimer = null;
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
    restoring = restoreFocus;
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
    if (v2) { resetScoped(); panel.querySelector(".stats-sub").textContent = ""; }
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
    let id;
    const next = () => { id = requestAnimationFrame(tick); counting.add(id); };
    function tick(now) {
      counting.delete(id);
      if (!panel.open || exitTimer !== null || !el.isConnected) return;
      let complete = true;
      for (const number of numbers) {
        const target = Number(number.dataset.to);
        const fraction = reduced() ? 1 : Math.max(0, Math.min(1, (now-start)/(target>=1000 ? 1200 : 900)));
        number.textContent = fmt(Math.round(target*(1-(1-fraction)**3)));
        complete = complete && fraction === 1;
      }
      if (!complete) next();
    }
    next();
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
    if (!data && v2) { scopedBlank(); return; }
    // Views with a scope say so through their status.
    if (failed && !v2) {
      body.removeAttribute("aria-busy"); body.className="stats-body stats-error";
      body.innerHTML=`<p role="alert">${esc(t("error.requestFailed"))}</p><button type="button" class="btn44" data-act="retry">${esc(tr("retry"))}</button>`; return;
    }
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
    const markup = phone ? `<div class="progress" ${many?"":"hidden"}>
      ${types.map((_,i)=>`<button type="button" data-go="${i}" aria-label="${i+1} / ${types.length}"></button>`).join("")}</div>
      <div class="deck" tabindex="0" role="region" aria-roledescription="carousel" aria-label="${esc(tr("title"))}">${cards}</div>
      <span class="sr-only" aria-live="polite"></span>
      ${many ? `<span class="deck-hint" aria-hidden="true"><svg viewBox="0 0 18 18"><path class="hint-trail" d="M2.25 6.75h2.25M1.5 11.25h3"/><path class="hint-chevron" d="m7.5 3.75 5.25 5.25-5.25 5.25"/></svg></span>` : ""}` : cards;
    // The public page's policy drops style attributes in markup, so the posters'
    // positions and sizes are set through the element instead.
    body.innerHTML = markup.replace(/ style="/g, ' data-css="');
    for (const el of body.querySelectorAll("[data-css]")) { el.style.cssText = el.dataset.css; el.removeAttribute("data-css"); }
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
    const id = ++generation;
    pending?.abort();
    const controller = new AbortController(); pending=controller;
    range=period; failed=false;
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
      pending=null; failed=true; paint();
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
    active="intro"; allHasPlays=false; hintDismissed=false; follow=Boolean(workspace); press=null; entry.setAttribute("aria-expanded","true");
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
        const periods = [{id: "all"}, {id: "30d"}], account = {id: "account", hidden: !accountVisible(), children: periods};
        return !v2 ? periods : workspace ? [account, {id: "session", hidden: kind === "history"}, {id: "device", children: periods}] : [{id: "session"}, account];
      },
      current: () => !v2 ? range : scope === "session" ? scope : scope + "." + range,
      commit: ([period, inner]) => { if (v2) choose({scope: period, range: inner}); else { follow = false; void load(period); } },
      allowed: () => !phone && panel.open && exitTimer === null && !pending && Boolean(data),
    });
    openView();
  });
  window.addEventListener("resize",layout);
  // WebKit may send resize while the query still has its old answer.
  remotePhone?.addEventListener?.("change", layout);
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
    root: () => panel, initialFocus: () => panel.querySelector(".icon-close"), escape: () => { if (!helpClosed()) close(); },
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
    if(v2 && scopedClick(btn)) return;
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
  // Account statistics close with the page and, on a Remote, with the connection.
  connection:connected=>onConnection?.(connected), confirm:fresh=>onConfirm?.(fresh),
  // Host only: this page starts or has ended deleting account records.
  deleting:active=>onDeleting?.(active), dispose:()=>onDispose?.()};
})();
