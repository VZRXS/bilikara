// WebKit can report a caught poll cancelled by navigation as a pageerror.
const POLLS = ['/api/state', '/api/ear-monitor/clock'];
// A test names further requests that its own reload cancels and the page catches.
export function watchStateReload(page, engineName, hostBase, reportError, caught = []) {
  const url = new URL(hostBase);
  const name = 'Fetch API cannot load ' + url.protocol.slice(0, -1);
  const messages = [...POLLS, ...caught].map(path => '//' + url.host + path + ' due to access control checks.');
  let reloading = false;
  page.on('pageerror', error => {
    // WebKit splits at the protocol colon. Playwright versions can leave
    // either one or both URL slashes at the start of the reported message.
    const cancelled = messages.some(message => error.message === name + ':' + message
      || error.name === name && (error.message === message || error.message === message.slice(1)));
    if (reloading && engineName === 'webkit' && cancelled) return;
    reportError(error);
  });
  return async function reloadWithState() {
    reloading = true;
    try {
      await page.reload({waitUntil: 'commit'});
      await page.waitForFunction(() => typeof state !== 'undefined' && Boolean(state.data));
    } finally {
      reloading = false;
    }
  };
}
