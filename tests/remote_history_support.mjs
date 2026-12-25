// Closing something on the Remote takes its entry back out of the browser's history. That step runs a
// moment later, and a page that is told to load during it drops the load (net::ERR_ABORTED).
export const historySettled = page => page.waitForFunction(() => (Number(history.state?.remoteDepth) || 0) === openRemoteLevels());
