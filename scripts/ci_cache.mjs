// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Only versioned CI/Bundle cache families are owned by this collector.
function family(key) {
  return key.match(/^(?:v\d+-)?(bk-(?:rust|apt|npm|pip)-[\w.-]+?)--/)?.[1]
    ?? key.match(/^(libav-v\d+-[\w]+-[\w]+|android-libav-v\d+-[\w-]+)-[a-f0-9]{64}$/)?.[1]
    ?? key.match(/^(xcodegen-[^-]+-[^-]+|bilikara-ffmpeg-signed-source)-/)?.[1];
}

export function obsoleteCaches(repository, rows, budget = 9_000_000_000) {
  if (!['vzrxs/bilikara-next', 'kevinx96/bilikara-next'].includes(repository?.toLowerCase())) {
    return {remove: [], bytes: rows.reduce((sum, row) => sum + row.size_in_bytes, 0),
      skipped: `Cache cleanup is disabled for repository ${repository}.`};
  }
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
    // GitHub's version encodes the cached paths and compression. Entries that
    // share a key but differ in version are separate live caches (for example
    // two jobs restoring the same source archive to different paths); only a
    // newer entry with the same version supersedes an older key.
    const identity = JSON.stringify([row.ref, group, row.version ?? '']);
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

export async function pruneCaches({github, context, core}) {
  const repository = `${context.repo.owner}/${context.repo.repo}`;
  const rows = await github.paginate(github.rest.actions.getActionsCacheList, {...context.repo, per_page: 100});
  const plan = obsoleteCaches(repository, rows);
  if (plan.skipped) {core.info(plan.skipped); return;}
  let removed = 0;
  for (const cache_id of plan.remove) {
    try {
      await github.rest.actions.deleteActionsCacheById({...context.repo, cache_id});
      removed++;
    } catch (error) {
      if (error.status !== 404) throw error;
      core.info(`Cache ${cache_id} was already removed.`);
    }
  }
  core.info(`Removed ${removed} caches; estimated remaining bytes: ${plan.bytes}`);
  if (plan.bytes > 9_000_000_000) core.warning('Protected or unmanaged caches exceed the build cache budget.');
}
