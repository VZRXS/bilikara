// Exercise the public navigation route, never expose a hidden panel by editing
// its DOM state. Casting is in the menu of the top bar; phones show it on Playback.
export async function openCastMenu(page) {
  const toggle = page.locator('#presentation-settings-toggle');
  if (!await toggle.isVisible()) await page.locator('[data-android-page="playback"]').click();
  if (await toggle.getAttribute('aria-expanded') !== 'true') await toggle.click();
  await page.waitForFunction(() => {
    const action = document.getElementById('cast-open');
    return !action.closest('[hidden], [inert], .hidden') && action.getClientRects().length && action.tabIndex >= 0;
  });
  await page.locator('#cast-settings').waitFor({ state: 'visible' });
  // The menu gets its place in the frame that first shows it. Without motion
  // nothing else waits for that frame, and after a change of the window's size
  // a reading before it still finds the previous place.
  await page.evaluate(async () => {
    await Promise.allSettled(document.getAnimations()
      .filter(animation => animation.effect?.getTiming().iterations !== Infinity)
      .map(animation => animation.finished));
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
}

// Low-frequency engine/downloader preferences now belong to Settings; quality
// and Hi-Res remain quick controls. Navigate before measuring the real input.
export async function openHostSettingControl(page, id) {
  const destination = await page.locator('#' + id).evaluate(node => ({
    quick: Boolean(node.closest('#cache-panel')),
    phone: document.documentElement.dataset.hostLayout === 'portrait'
      && ['android', 'ios'].includes(document.documentElement.dataset.hostPlatform),
  }));
  if (await page.locator('#presentation-settings-toggle').getAttribute('aria-expanded') === 'true') {
    await page.locator('#presentation-settings-toggle').click();
  }
  if (destination.quick) {
    if (destination.phone) await page.locator('[data-android-page="my"]').click();
    else if (!await page.locator('#cache-panel').isVisible()) await page.locator('#cache-settings-toggle').click();
  } else if (destination.phone) {
    if (!await page.locator('#host-workspace-settings').evaluate(panel => !panel.closest('[hidden], [inert]'))) {
      await page.locator('[data-android-page="my"]').click();
      await page.locator('#android-open-settings').click();
    }
  } else {
    // At the desktop minimum width the runtime popover can cover the rail.
    // Dismiss it through its trigger before activating the Settings owner.
    if (await page.locator('#cache-settings-toggle').getAttribute('aria-expanded') === 'true') {
      await page.locator('#cache-settings-toggle').click();
    }
    await page.locator('#cache-panel').waitFor({ state: 'hidden' });
    if (await page.locator('#work-rail-settings').getAttribute('aria-selected') !== 'true'
        || !await page.locator('#host-workspace-settings').isVisible()) {
      await page.locator('#work-rail-settings').click();
    }
  }
  await page.locator('#' + id).waitFor({ state: 'visible' });
  await page.evaluate(() => Promise.allSettled(document.getAnimations()
    .filter(animation => animation.effect?.getTiming().iterations !== Infinity)
    .map(animation => animation.finished)));
}
