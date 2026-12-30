// Load CSS through ordinary stylesheet requests: WebKit rejects addStyleTag
// when an injected sheet's resource load errors. All traffic remains local.
export async function loadOfflineHost(page, html, read) {
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== 'http://bilikara.test') return route.abort();
    if (url.pathname === '/') return route.fulfill({contentType: 'text/html; charset=utf-8',
      body: html.replace(/<script\b[^>]*>[\s\S]*?<\/script>/g, '')});
    if (/^\/[\w-]+\.css$/.test(url.pathname)) return route.fulfill({contentType: 'text/css; charset=utf-8', body: read(url.pathname.slice(1))});
    return route.fulfill({status: 404, body: ''});
  });
  await page.goto('http://bilikara.test/');
  // Labels are written with it in every part of the page.
  await page.addScriptTag({content: read('export-guard.js')});
}
