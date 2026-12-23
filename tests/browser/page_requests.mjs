import assert from 'node:assert/strict';

/**
 * A page that starts reports what it can play and starts its song by itself.
 * The replies carry the Host's own snapshot, which would replace the one a
 * test publishes. Call this before `goto` and wait for the result before the
 * test takes over the page's state.
 */
export function settledRequests(page) {
  const pending = new Set(), ours = request => /\/api\/(?!events|ear-monitor\/clock)/.test(request.url());
  let last = Date.now();
  const done = request => { if (pending.delete(request)) last = Date.now(); };
  page.on('request', request => { if (ours(request)) { pending.add(request); last = Date.now(); } });
  page.on('requestfinished', done);
  page.on('requestfailed', done);
  return async () => {
    for (let i = 0; i < 400; i++) {
      if (!pending.size && Date.now() - last > 300) return;
      await new Promise(resolve => setTimeout(resolve, 25));
    }
    assert.fail(`still waiting for ${[...pending].map(request => request.url()).join(', ')}`);
  };
}
