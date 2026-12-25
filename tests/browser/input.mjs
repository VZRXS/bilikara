// When to press, and what the page received if a press came to nothing.
const TYPES = ['pointerdown', 'pointercancel', 'mousedown', 'mouseup', 'click', 'dragstart', 'drop', 'dragend'];
/** Starts to write down presses and drags. */
export const watchInput = page => page.evaluate(types => {
  const name = node => node?.dataset?.letter || node?.id || String(node?.className?.baseVal ?? node?.className ?? node?.tagName).slice(0, 40);
  globalThis.inputLog = [];
  for (const type of types) document.addEventListener(type, event => {
    inputLog.push([Math.round(performance.now()), type, name(event.target), name(document.elementFromPoint(event.clientX, event.clientY))].join(' '));
    if (inputLog.length > 40) inputLog.shift();
  }, true);
}, TYPES);
/** The log with the page's message, to be added to an assertion. */
export const inputSeen = page => page.evaluate(() => JSON.stringify({now: Math.round(performance.now()), input: globalThis.inputLog,
  toast: document.getElementById('app-toast')?.textContent}));
/** A page that has just been chosen slides in: a press at once can start on one
 * control and end on the next, which nobody's hand does. */
export const atRest = page => page.evaluate(async()=>{await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));await Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getComputedTiming().endTime!==Infinity).map(a=>a.finished));});
