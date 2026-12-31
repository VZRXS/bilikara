// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function (root) {
  "use strict";
  const id = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, "0")).join("");
  const opaque = value => typeof value === "string" && /^[a-zA-Z0-9_-]{1,96}$/.test(value);
  const fold = value => value.normalize("NFKC").toLowerCase();
  const key = item => JSON.stringify([fold(item.title), item.size]);
  const error = code => Object.assign(new Error(code), {code});

  // Never serialize a File, its relative path, or even our display record.
  function describe(file, folder = "") {
    const title = file.name.replace(/\.[^.]+$/, "");
    if (!title.trim() || /[\\/\x00-\x1f]/.test(file.name) || !Number.isSafeInteger(file.size) || file.size < 0) throw error("file_gone");
    if (new TextEncoder().encode(JSON.stringify(title)).length > 59000) throw error("invalid_file");
    return {file_id:id(), title, size:file.size, folder, file};
  }
  const publicEntry = ({file_id, title, size}) => ({file_id, title, size});

  async function publish(entries, sharing, post) {
    const catalog_id = id(), encoder = new TextEncoder();
    let offset = 0, items = [], bytes = 0;
    const send = final => post("share", {catalog_id, sharing, offset, items, final});
    for (const entry of entries) {
      const item = publicEntry(entry);
      const length = encoder.encode(JSON.stringify(item)).length + 1;
      if (length > 60000) throw error("invalid_file");
      if (length + bytes > 60000) {
        await send(false);
        offset += items.length;
        items = [];
        bytes = 0;
      }
      items.push(item);
      bytes += length;
    }
    await send(true);
  }

  function library(post, session) {
    let groups = [], shared = new Map(), sharing = false;
    const requested = new Map();
    // Keep only pending suffixes in this tab. A refresh loses the File itself.
    const retryKey = "bilikara.localVideo.retry";
    function suffix(fileId, value) {
      if (!session) return;
      try {
        const data = JSON.parse(root.sessionStorage.getItem(retryKey) || "{}");
        const entries = new Map(data.session === session ? data.entries : []);
        if (value === undefined) return entries.get(fileId);
        if (value === null) entries.delete(fileId);
        else entries.set(fileId, value);
        if (!entries.size) root.sessionStorage.removeItem(retryKey);
        else root.sessionStorage.setItem(retryKey, JSON.stringify({session, entries:[...entries].slice(-64)}));
      } catch { /* Storage may be disabled. Never assume partial data is reusable. */ }
    }
    const all = () => groups.flatMap(group => group.entries);
    async function update(next, enabled) {
      const entries = next.flatMap(group => group.entries);
      if (entries.length > 20000) throw error("too_many_files");
      const visible = enabled ? entries : [];
      if (enabled || sharing) await publish(visible, enabled, post);
      groups = next;
      shared = new Map(visible.map(item => [item.file_id, item]));
      sharing = enabled;
    }
    return {
      get count() { return all().length; },
      get sharing() { return sharing; },
      folders: () => groups.map(({id, name, entries}) => ({id, name, count:entries.length})),
      async add(files, directory) {
        const entries = [];
        let name = "";
        for (const file of files) {
          const parts = directory ? file.webkitRelativePath.split("/").slice(0, -1) : [];
          if ([...parts, file.name].some(part => part.startsWith(".") || part === "__MACOSX")) continue;
          name = parts[0] || "";
          if (entries.length >= 20000) throw error("too_many_files");
          entries.push(describe(file, parts[parts.length - 1]));
        }
        if (!entries.length) throw error("no_files");
        await update([...groups, {id:id(), name, entries}], sharing);
      },
      remove: folder => update(groups.filter(group => group.id !== folder), sharing),
      share: enabled => update(groups, enabled),
      search(query) {
        const words = fold(query).trim().split(/\s+/);
        return all().filter(entry => {
          const text = fold(entry.file.name + " " + entry.folder);
          return words.every(word => text.includes(word));
        });
      },
      async register(entry) {
        const result = await post("register", publicEntry(entry));
        if (result.file_id !== entry.file_id || !opaque(result.device_id)) throw error("invalid_file");
        requested.set(entry.file_id, entry);
        return {file_id:entry.file_id, device_id:result.device_id};
      },
      async resume(event, file) {
        const item = describe(file);
        const extension = suffix(event.file_id);
        if (item.size !== event.size || item.title !== event.title ||
            extension !== undefined && file.name !== event.title + extension) throw error("wrong_file");
        item.file_id = event.file_id;
        // The first order can arrive on SSE before the HTTP receipt.
        requested.set(item.file_id, item);
        try {
          await post("resume", {transfer_id:event.transfer_id, ...publicEntry(item)});
        } catch (error) {
          if (requested.get(item.file_id) === item) requested.delete(item.file_id);
          throw error;
        }
      },
      retain(fileId) {
        const entry = requested.get(fileId) || shared.get(fileId);
        if (!entry) return;
        requested.set(fileId, entry);
        suffix(fileId, entry.file.name.slice(entry.title.length));
      },
      lookup: fileId => requested.get(fileId) || shared.get(fileId),
      release(fileId) {
        requested.delete(fileId);
        suffix(fileId, null);
      },
      clear() {
        groups = [];
        shared.clear();
        requested.clear();
        sharing = false;
        try { if (session) root.sessionStorage.removeItem(retryKey); } catch { /* No tab storage. */ }
      },
    };
  }

  // One private SSE stream per page. Only the Host chooses ranges, including
  // probes and retries. A newer stream may repeat its still outstanding range.
  function sender({lookup, send, stop, paint, retain, release, failed, unsupported}) {
    let active = null, inflight = null, lastSeq = -1, pending = Promise.resolve();
    let generation = 0, stopped;
    function reset() {
      generation++;
      if (active) stopped = active.transfer_id;
      active = null;
      inflight?.abort();
      paint(null);
    }
    async function cancel(reason = "cancelled") {
      const event = active;
      if (!event) return;
      reset();
      await stop({transfer_id:event.transfer_id, reason});
    }
    async function block(event, ticket) {
      if (ticket !== generation) return;
      const entry = lookup(event.file_id);
      if (!entry) return cancel("file_gone");
      const {offset, length, block_id} = event;
      if (!opaque(block_id) || !Number.isSafeInteger(offset) || offset < 0
          || !Number.isSafeInteger(length) || length < 1 || length > 1024 * 1024
          || offset > entry.size - length) return cancel("invalid_block");
      let bytes;
      try {
        bytes = await entry.file.slice(offset, offset + length).arrayBuffer();
        if (bytes.byteLength !== length) throw error("file_gone");
      } catch {
        if (ticket === generation) await cancel("file_gone");
        return;
      }
      if (ticket !== generation) return;
      inflight = new AbortController();
      try {
        await send({transfer_id:event.transfer_id, block_id, offset}, bytes, inflight.signal);
      } catch (cause) {
        if (ticket !== generation) return;
        // A lost reply is ambiguous. Wait for another order, never push a retry.
        if (cause.status) {
          reset();
          failed("block_refused");
        } else paint({...event, phase:"waiting"});
      } finally {
        inflight = null;
      }
    }
    function receive(event) {
      if (!Number.isSafeInteger(event?.seq) || event.seq <= lastSeq || !opaque(event.file_id)) return;
      lastSeq = event.seq;
      if (event.phase === "release") {
        if (active?.file_id === event.file_id) reset();
        release(event.file_id);
        return;
      }
      if (!opaque(event.transfer_id) || event.transfer_id === stopped) return;
      if (event.phase === "end") {
        if (active?.transfer_id === event.transfer_id && event.file_id === active.file_id) {
          if (event.reason === "unsupported") unsupported?.(event.file_id);
          reset();
        }
        return;
      }
      if (!["waiting", "block", "slowed", "reselect"].includes(event.phase)) return;
      if (active && active.transfer_id !== event.transfer_id) reset();
      if (active && event.file_id !== active.file_id) return;
      if (!active && event.phase !== "reselect") retain?.(event.file_id);
      active = event;
      paint(event);
      if (event.phase === "block") {
        const ticket = generation;
        pending = pending.then(() => block(event, ticket)).catch(() => failed("interrupted"));
      }
      return pending;
    }
    return {receive, cancel, reset};
  }

  root.BilikaraLocalVideoFiles = {describe, library, sender, key, opaque};
})(globalThis);
