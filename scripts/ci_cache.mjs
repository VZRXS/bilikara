// Only versioned CI/Bundle cache families are owned by this collector.
function family(key) {
  return key.match(/^(?:v\d+-)?(bk-(?:rust|apt|npm|pip)-[\w.-]+?)--/)?.[1]
    ?? key.match(/^(libav-v\d+-[\w]+-[\w]+|android-libav-v\d+-[\w-]+)-[a-f0-9]{64}$/)?.[1]
    ?? key.match(/^(xcodegen-[^-]+-[^-]+|bilikara-ffmpeg-signed-source)-/)?.[1];
}

export function obsoleteCaches(rows, budget = 9_000_000_000) {
  const remove = [], latest = new Map();
  let bytes = 0;
  // Snapshot the entire inventory before deleting by immutable ID. A concurrent
  // save can never be mistaken for the older key observed in this snapshot.
  for (const row of [...rows].sort((a, b) => b.created_at.localeCompare(a.created_at) || b.id - a.id)) {
    bytes += row.size_in_bytes;
    if (!['refs/heads/main', 'refs/heads/build/next-ci'].includes(row.ref)) continue;
    const group = family(row.key);
    const retired = !group && /-(?:ci-test-workspace-v1|ci-desktop-bundle-workspace-v1)-/.test(row.key);
    if (!group && !retired) continue;
    const identity = row.ref + '/' + group;
    if (retired || latest.has(identity)) {
      remove.push(row.id);
      bytes -= row.size_in_bytes;
    } else latest.set(identity, row);
  }
  // Keep the Linux C prerequisite and macOS check graph warm. Unmanaged
  // workflows count towards the budget but retain ownership of their entries.
  const disposable = [...latest.values()].filter(row => !/libav-v\d+-Linux-|bk-rust-macOS-[^-]+-test--/.test(row.key))
    .sort((a, b) => a.last_accessed_at.localeCompare(b.last_accessed_at) || a.id - b.id);
  for (const row of disposable) {
    if (bytes <= budget) break;
    remove.push(row.id);
    bytes -= row.size_in_bytes;
  }
  return {remove, bytes};
}
