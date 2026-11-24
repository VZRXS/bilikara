"use strict";
// Teardown that cannot be cut short. node:test skips every later t.after hook
// once one throws, and a plain sequence of awaits in a finally block stops at
// the first rejection; either way a Host or browser can outlive its test and
// keep the file from exiting. Run every step in order, then rethrow the first
// failure (with any others attached).
async function releaseAll(steps) {
  const errors = [];
  for (const step of steps) {
    try {if (step) await step();} catch (error) {errors.push(error);}
  }
  if (errors.length === 1) throw errors[0];
  if (errors.length) throw new AggregateError(errors, `${errors.length} cleanup steps failed: ${errors.map(error => error?.message).join('; ')}`);
}
module.exports = {releaseAll};
