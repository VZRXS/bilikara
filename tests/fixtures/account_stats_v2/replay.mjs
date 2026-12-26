// Shared test driver. The consumer supplies the system under test and its observers.
import assert from 'node:assert/strict';
import fixture from './batches.json' with {type:'json'};
import cases from './scenarios.json' with {type:'json'};

export async function replayClock(trace, create) {
  let mono = 0;
  const clock = {
    monotonicMs: () => mono,
    utcMs: () => fixture.now_ms + mono
  };
  const subject = await create(clock);
  try {
    for (const [at, action, expected] of trace.steps) {
      assert.ok(Number.isSafeInteger(at) && at >= mono, 'monotonic test input');
      mono = at;
      await subject.dispatch(action);
      assert.equal(await subject.idleTriggers(), expected, trace.case+' @'+at+' '+action);
    }
  } finally {
    await subject.close?.();
  }
}

export async function replayTwoHosts(subject) {
  for (const {step,A,B} of cases.two_hosts) {
    await subject.dispatch(step);
    for (const [host,expected] of Object.entries({A,B})) {
      if (expected === null) continue;
      const {session,account} = await subject.read(host);
      assert.deepEqual([
        session.totals.plays, account.totals.plays,
        account.lifetime.confirmed_plays, account.sync.pending
      ], expected, step+' on '+host);
    }
  }
}
