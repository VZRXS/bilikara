import assert from 'node:assert/strict';

/**
 * A page that starts reports what it can play and starts its song by itself.
 * The replies carry the Host's own snapshot, which would replace the one a
 * test publishes. Call this before `goto` and wait for the result before the
 * test takes over the page's state.
 */
export function settledRequests(page) {
  const pending = new Set(), ours = request => /\/api\/(?!events|ear-monitor\/clock)/.test(request.url());
  // The clock of the ear monitor is asked again and again. It is no reason to wait for
  // silence, but a page must not be left in the middle of a question: WebKit reports that.
  const polls = new Set(), poll = request => /\/api\/ear-monitor\/clock/.test(request.url());
  let last = Date.now();
  const done = request => { polls.delete(request); if (pending.delete(request)) last = Date.now(); };
  page.on('request', request => { if (poll(request)) polls.add(request); if (ours(request)) { pending.add(request); last = Date.now(); } });
  page.on('requestfinished', done);
  page.on('requestfailed', done);
  const quiet = async () => {
    for (let i = 0; i < 400; i++) {
      if (!pending.size && !polls.size && Date.now() - last > 300) return;
      await new Promise(resolve => setTimeout(resolve, 25));
    }
    assert.fail(`still waiting for ${[...pending].map(request => request.url()).join(', ')}`);
  };
  // The clock may ask again right after the silence. A page that is about to be left
  // asks no more, so that nothing is cut off on the way to the next address.
  quiet.leave = async address => {
    await page.evaluate(() => {
      const ask = window.fetch;
      window.fetch = (...request) => /\/api\/ear-monitor\/clock/.test(String(request[0]?.url || request[0]))
        ? new Promise(() => {}) : ask(...request);
    });
    await quiet();
    return page.goto(address);
  };
  return quiet;
}
