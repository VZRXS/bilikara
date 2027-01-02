// The routes of local videos as the shell and the pages of a Host use them.
import assert from 'node:assert/strict';
import { setTimeout as delay } from 'node:timers/promises';
import { waitFor } from './native_host_support.mjs';

export const shellPath = '/api/app/local-video';
export const shellHeader = { 'X-Bilikara-Shutdown-Token': 'fixture-shutdown-capability' };
export const encode = value => Buffer.from(value, process.platform === 'win32' ? 'utf16le' : 'utf8').toString('base64');
export const shell = (host, op, fields = {}) => host.api(shellPath, { op, ...fields }, shellHeader);
export const offer = (host, kind, file) => shell(host, 'offer', { kind, path: encode(file) });

export const videos = (client, action, body) => client.api('/api/local-videos/' + action, body);
export const folders = host => videos(host, 'folders');
export const search = (client, q = '', { offset = 0, limit = 96 } = {}) =>
  videos(client, 'search?' + new URLSearchParams({ device_id: 'host', q, offset, limit }));

export async function edit(host, action, fields) {
  const { revision } = await folders(host);
  return videos(host, action, { expected_revision: revision, ...fields });
}
export const share = (host, sharing) => edit(host, 'settings', { sharing });
export const removeFolder = (host, folder_id) => edit(host, 'remove', { folder_id });

// A folder that was never read has no time of its last reading.
export const scanned = (host, after = null) => waitFor(async () => {
  const status = await folders(host);
  return status.folders.every(folder => folder.state === 'unreadable'
    || folder.updated_at !== null && (after === null || folder.updated_at > after)) && status;
}, 'the folders were not read', 30000);

// Returns the ID of the folder, whether it is new or was known before.
export async function addFolder(host, directory) {
  const known = new Set((await folders(host)).folders.map(folder => folder.id));
  const { grant } = await offer(host, 'folder', directory);
  await edit(host, 'add', { grant });
  const now = (await folders(host)).folders;
  return (now.find(folder => !known.has(folder.id)) || now.at(-1)).id;
}

// The time of a reading has whole seconds only.
export async function updateFolders(host) {
  const { updated_at } = await folders(host);
  while (updated_at !== null && Math.floor(Date.now() / 1000) <= updated_at) await delay(50);
  await edit(host, 'update');
  return scanned(host, updated_at);
}

export async function requestSong(client, file_id, fields) {
  const queue = state => [state.current_item, ...state.playlist].filter(Boolean);
  const before = new Set(queue(await client.api('/api/state')).map(item => item.id));
  const state = await client.api('/api/playlist/add', { local_video: { device_id: 'host', file_id },
    position: 'tail', allow_repeat: false, requester_name: 'Alice', ...fields });
  const item = queue(state).find(item => !before.has(item.id));
  assert.equal(item?.local_video?.transferring, false);
  return item.id;
}
