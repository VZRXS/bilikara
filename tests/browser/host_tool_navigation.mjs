// Exercise the public navigation route, never expose a hidden panel by editing
// its DOM state. Desktop uses Tools; native phone layouts keep the controls on My.
export async function openHostDeviceTools(page) {
  const phone = await page.evaluate(() => document.documentElement.dataset.hostLayout === 'portrait'
    && ['android', 'ios'].includes(document.documentElement.dataset.hostPlatform));
  if (phone) {
    if (await page.locator('#android-settings-back').isVisible()) await page.locator('#android-settings-back').click();
    if (!await page.locator('#android-my-page').isVisible()) {
      await page.locator('[data-android-page="my"]').click();
    }
  } else if (await page.locator('#work-rail-tools').getAttribute('aria-selected') !== 'true'
      || !await page.locator('#host-workspace-tools').isVisible()) {
    await page.locator('#work-rail-tools').click();
  }
  await page.waitForFunction(() => {
    const panel = document.getElementById('purek-settings').closest('[data-host-workspace-panel], #android-my-page');
    const action = document.getElementById('purek-open');
    return panel && !action.closest('[hidden], [inert], [aria-hidden="true"]') && action.getClientRects().length && action.tabIndex >= 0;
  });
  await page.locator('#purek-settings').waitFor({ state: 'visible' });
  await page.evaluate(() => Promise.allSettled(document.getAnimations()
    .filter(animation => animation.effect?.getTiming().iterations !== Infinity)
    .map(animation => animation.finished)));
}

// Low-frequency engine/downloader preferences now belong to Settings; quality
// and Hi-Res remain quick controls. Navigate before measuring the real input.
export async function openHostSettingControl(page, id) {
  const destination = await page.locator('#' + id).evaluate(node => ({
    quick: Boolean(node.closest('#cache-panel')),
    phone: document.documentElement.dataset.hostLayout === 'portrait'
      && ['android', 'ios'].includes(document.documentElement.dataset.hostPlatform),
  }));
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
