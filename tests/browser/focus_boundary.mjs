import assert from 'node:assert/strict';

// Sample the painted surface just inside the inset outline. The native Host
// backdrop includes theme gradients behind translucent fields.
// A solid action paints its line 3px inside the fill (see AGENTS.md, Focus Visual Standard).
export async function assertFocusBoundary(control, shell = false, offset = '-1px') {
  const owner = shell ? control.locator('..') : control;
  const screenshot = (await owner.screenshot()).toString('base64');
  const paint = await control.evaluate(async (node, {shell, screenshot}) => {
    const owner = shell ? node.parentElement : node;
    const style = getComputedStyle(owner);
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 1;
    const ctx = canvas.getContext('2d', {willReadFrequently:true});
    const fill = color => { ctx.fillStyle = color; ctx.fillRect(0, 0, 1, 1); };
    const luminance = () => {
      const rgb = [...ctx.getImageData(0, 0, 1, 1).data].slice(0, 3).map(v => v / 255)
        .map(v => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
      return rgb[0] * .2126 + rgb[1] * .7152 + rgb[2] * .0722;
    };
    const image = new Image();
    image.src = 'data:image/png;base64,' + screenshot;
    await image.decode();
    const scale = image.height / owner.getBoundingClientRect().height;
    ctx.drawImage(image, Math.floor(image.width / 2), Math.round((3 - parseFloat(style.outlineOffset)) * scale), 1, 1, 0, 0, 1, 1);
    const surface = luminance();
    fill(style.outlineColor);
    const ring = luminance();
    return {active:node === document.activeElement, visible:Boolean(owner.getClientRects().length) && !node.closest('[hidden],[inert]'),
      focused:shell ? owner.matches(':focus-within') : node.matches(':focus-visible'),
      style:style.outlineStyle, width:style.outlineWidth, offset:style.outlineOffset, color:style.outlineColor,
      contrast:(Math.max(ring,surface)+.05)/(Math.min(ring,surface)+.05)};
  }, {shell, screenshot});
  assert.ok(paint.active && paint.visible && paint.focused, JSON.stringify(paint));
  assert.deepEqual([paint.style,paint.width,paint.offset], ['solid','1px',offset]);
  assert.ok(paint.contrast >= 3, JSON.stringify(paint));
}
