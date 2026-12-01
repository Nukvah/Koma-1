// How fast the UI feels, measured in a real browser (Chromium, through
// Playwright) at desktop QHD, 2560 x 1440: the first target device
// (DIRECTION.md). `cargo xtask budgets` runs it against the
// image serving the made-up library and reports what it prints; no budget
// is set on these numbers yet (owner's choice: measure first).
//
// Usage: node speed.cjs <base URL> <sign-in header> <account> (Playwright
// found through NODE_PATH, or installed beside it).
// Prints one JSON object a line: {"name", "ms", "note"}.
const { chromium } = require('playwright');

const [base, header, user] = process.argv.slice(2);
if (!base || !header || !user) {
  console.error('usage: node speed.cjs <base URL> <sign-in header> <account>');
  process.exit(2);
}
const say = (name, ms, note) => console.log(JSON.stringify({ name, ms: Math.round(ms * 10) / 10, note }));
const median = xs => { const s = [...xs].sort((a, b) => a - b); return s[Math.floor(s.length / 2)]; };

(async () => {
const browser = await chromium.launch();
const context = await browser.newContext({
  viewport: { width: 2560, height: 1440 },
  extraHTTPHeaders: { [header]: user },
});

// The slowest interaction the browser saw on a page (the Event Timing
// API's duration: input to the next paint, what INP is made of).
const watchInteractions = () => {
  window.__slowest = 0;
  new PerformanceObserver(list => {
    for (const e of list.getEntries()) if (e.interactionId) window.__slowest = Math.max(window.__slowest, e.duration);
  }).observe({ type: 'event', buffered: true, durationThreshold: 16 });
};
await context.addInitScript(watchInteractions);
// Hover prefetches (Speculation Rules) go out without extraHTTPHeaders, so
// here they would fetch the sign-in page, and a click would show it. A real
// sign-in proxy adds its header to them too; here the rules are taken out of
// every page, and clicks are timed without a prefetch: the slower case, as
// in a browser without Speculation Rules.
await context.route(u => u.origin === new URL(base).origin && !u.pathname.startsWith('/a/') && !u.pathname.startsWith('/p/') && u.pathname !== '/search/quick' && u.pathname !== '/jobs/events', async route => {
  const r = await route.fetch();
  const type = r.headers()['content-type'] || '';
  if (!type.startsWith('text/html')) return route.fulfill({ response: r });
  const body = (await r.text()).replace(/<script type="speculationrules">[\s\S]*?<\/script>/, '');
  return route.fulfill({ response: r, body });
});

try {
  // The library page, opened cold (a new page, nothing cached in it).
  const page = await context.newPage();
  await page.goto(base + '/', { waitUntil: 'load' });
  const paints = () => page.evaluate(() => new Promise(done => {
    const nav = performance.getEntriesByType('navigation')[0];
    let fcp = 0;
    let lcp = 0;
    new PerformanceObserver(l => { for (const e of l.getEntries()) if (e.name === 'first-contentful-paint') fcp = e.startTime; })
      .observe({ type: 'paint', buffered: true });
    new PerformanceObserver(l => { for (const e of l.getEntries()) lcp = e.startTime; })
      .observe({ type: 'largest-contentful-paint', buffered: true });
    setTimeout(() => done({
      origin: performance.timeOrigin, ttfb: nav.responseStart, fcp, lcp,
      ready: nav.domContentLoadedEventEnd,
    }), 500);
  }));
  const t = await paints();
  say('library: first byte', t.ttfb, '/');
  say('library: first paint', t.fcp, '/');
  say('library: largest paint', t.lcp, '/ (covers)');
  say('library: ready (DOMContentLoaded)', t.ready, '/');

  // The grid's switch to the table, and a filter pill (U wave 1-1): each a
  // click to the next screen painted, then back to the grid.
  for (const [what, link] of [
    ['the table', '.seg a[href*="view=table"]'],
    ['a filter (Unread)', '.lib-head .pills a[href*="show=unread"]'],
    // Recent and Collections from the sidebar (U wave 1-2, 1-3).
    ['Recent', '.side-link[href="/recent"]'],
    ['Collections', '.side-link[href^="/collections"]'],
  ]) {
    const at = Date.now();
    await page.locator(link).first().click();
    await page.waitForLoadState('load');
    const p = await paints();
    say('click to the next screen painted: ' + what, p.origin + p.fcp - at, page.url().replace(base, ''));
    await page.goto(base + '/', { waitUntil: 'load' });
  }

  // Quick search (U wave 4-1): `/` to the panel on screen, then a letter
  // typed to its results painted (each from the key's own time), then
  // ⇧↵ to the page of all results painted (wave 4-2).
  {
    const timed = (key, ready) => page.evaluate(([key, ready]) => new Promise(resolve => {
      addEventListener('keydown', e => {
        if (e.key !== key) return;
        const start = e.timeStamp;
        const wait = () => {
          if (document.querySelector(ready)) requestAnimationFrame(() => resolve(performance.now() - start));
          else if (performance.now() - start > 3000) resolve(-1);
          else requestAnimationFrame(wait);
        };
        wait();
      }, { capture: true, once: true });
    }), [key, ready]).catch(() => -1);
    const word = await page.evaluate(() => {
      const t = document.querySelector('.tile-text b');
      return t ? t.textContent.trim().split(/\s+/)[0].slice(0, 4).toLowerCase() : 'a';
    });
    let done = timed('/', '#qs[open]');
    await page.waitForTimeout(50);
    await page.keyboard.press('/');
    say('quick search: panel open', await done, 'key to the panel on screen');
    await page.keyboard.type(word.slice(0, -1));
    await page.waitForTimeout(400);
    done = timed(word.slice(-1), `#qs-body .qs-item`);
    await page.evaluate(() => { document.getElementById('qs-body').innerHTML = ''; });
    await page.keyboard.press(word.slice(-1));
    say('quick search: results as you type', await done, `key to results painted ("${word}")`);
    const at = Date.now();
    await page.keyboard.press('Shift+Enter');
    await page.waitForURL(u => u.pathname === '/search');
    await page.waitForLoadState('load');
    const p = await paints();
    say('click to the next screen painted: all results', p.origin + p.fcp - at, page.url().replace(base, ''));
    await page.goto(base + '/', { waitUntil: 'load' });
  }

  // Organise mode (U wave 6-0): Organise on the library, every cover a
  // checkbox; then back.
  {
    const organise = page.locator('a[data-organise]').first();
    if (await organise.count()) {
      const at = Date.now();
      await organise.click();
      await page.waitForLoadState('load');
      const p = await paints();
      say('click to the next screen painted: organise mode', p.origin + p.fcp - at, page.url().replace(base, ''));
      await page.goto(base + '/', { waitUntil: 'load' });
    }
  }

  // A click to the next screen painted: a series from the library (the
  // click's time, then the new page's first paint, on one clock).
  const clicked = Date.now();
  await page.locator('a[href^="/s/"]').first().click();
  await page.waitForLoadState('load');
  const s = await paints();
  say('click to the next screen painted: a series', s.origin + s.fcp - clicked, page.url().replace(base, ''));

  // Select mode (U wave 2-2): Select on the series page, then back.
  {
    const series = page.url();
    const at = Date.now();
    await page.locator('.series-actions a[href$="select"]').first().click();
    await page.waitForLoadState('load');
    const p = await paints();
    say('click to the next screen painted: select mode', p.origin + p.fcp - at, page.url().replace(base, ''));
    await page.goto(series, { waitUntil: 'load' });
  }

  // The organise flows (U wave 6): each one opened from the series, then
  // Move's plan following a typed search.
  {
    const series = page.url();
    const id = new URL(series).pathname.split('/')[2];
    const details = await page.locator('a.menu-item[href^="/details?"]').first().getAttribute('href').catch(() => null);
    const flows = [['move', '/move?s=' + id], ['naming standard', '/naming?s=' + id], ['add files', '/add?s=' + id]];
    if (details) flows.push(['details', details]);
    for (const [name, href] of flows) {
      const at = Date.now();
      await page.goto(base + href, { waitUntil: 'load' });
      const p = await paints();
      say('organise: ' + name + ', first paint', p.origin + p.fcp - at, href);
    }
    await page.goto(base + '/move?s=' + id, { waitUntil: 'load' });
    const find = page.locator('[data-find]').first();
    if (await find.count()) {
      const at = Date.now();
      const done = page.waitForResponse(r => r.url().includes('/move?') && r.request().resourceType() === 'fetch', { timeout: 5000 }).catch(() => null);
      await find.fill('a');
      const r = await done;
      if (r) await r.finished().catch(() => {});
      await page.waitForTimeout(0);
      say('organise: move, the targets after typing', r ? Date.now() - at : -1, 'typed to the new list in place (220 ms of it is the wait for typing to stop)');
    }
    await page.goto(series, { waitUntil: 'load' });
  }

  // The reader: each turn (PageDown, the same in either direction) timed
  // from the key's own time to the frame after the new page is on screen.
  await page.locator('a[href^="/r/"]').first().click();
  await page.waitForLoadState('load');
  await page.waitForTimeout(800);
  // The tap zones shown on an account's first book (U wave 3-2): any key
  // puts them away, and is not a turn.
  if (await page.evaluate(() => document.body.classList.contains('hint'))) {
    await page.keyboard.press('Escape');
    await page.waitForTimeout(100);
  }
  // The reader's settings sheet (U wave 3-2): the key to the frame after
  // the sheet is on screen, before the turns (a short book ends in them).
  {
    const done = page.evaluate(() => new Promise(resolve => {
      addEventListener('keydown', e => {
        const start = e.timeStamp;
        const wait = () => {
          const s = document.getElementById('rd-settings');
          if (s && !s.hidden) requestAnimationFrame(() => resolve(performance.now() - start));
          else if (performance.now() - start > 3000) resolve(-1);
          else requestAnimationFrame(wait);
        };
        wait();
      }, { once: true });
    })).catch(() => -1);
    await page.waitForTimeout(50);
    await page.keyboard.press('o');
    say('reader: settings sheet open', await done, 'key to the sheet on screen');
    await page.keyboard.press('Escape');
    await page.waitForTimeout(100);
  }
  const book = new URL(page.url()).pathname.split('/')[2];
  const turns = [];
  for (let i = 0; i < 10; i++) {
    const before = page.url();
    // A turn past the book's end leaves the page (the next book, the
    // series): that ends the measuring, it is no error.
    const done = page.evaluate(() => new Promise(resolve => {
      const last = location.pathname;
      const visible = im => { const r = im.getBoundingClientRect(); return r.width > 100 && r.right > 0 && r.left < innerWidth; };
      const old = new Set([...document.images].filter(visible).map(im => im.currentSrc));
      addEventListener('keydown', e => {
        const start = e.timeStamp;
        // A page on screen that was not there before, loaded.
        const shown = () => [...document.images]
          .some(im => visible(im) && im.complete && im.naturalWidth && !old.has(im.currentSrc));
        const wait = () => {
          if (location.pathname !== last && shown()) requestAnimationFrame(() => resolve(performance.now() - start));
          else if (performance.now() - start > 3000) resolve(-1);
          else requestAnimationFrame(wait);
        };
        wait();
      }, { once: true });
    })).catch(() => -1);
    await page.waitForTimeout(50);
    await page.keyboard.press('PageDown');
    const took = await done;
    if (took < 0) break;
    await page.waitForLoadState('load').catch(() => {});
    if (took < 0 || page.url() === before) break;
    turns.push(took);
    await page.waitForTimeout(150);
  }
  if (turns.length) {
    say('reader: page turn, median', median(turns), turns.length + ' turns, key to the new page in place for the next frame');
    say('reader: page turn, slowest', Math.max(...turns), turns.length + ' turns');
  } else {
    say('reader: page turn', -1, 'no turn happened');
  }
  say('slowest interaction (Event Timing)', await page.evaluate(() => window.__slowest || 0).catch(() => 0), 'input to next paint, on the reader; 0: all under 16 ms');

  // The end of the volume (U wave 3-3), opened from the reader.
  {
    const at = Date.now();
    await page.goto(base + '/r/' + book + '/end', { waitUntil: 'load' });
    const p = await paints();
    say('end of the volume: first paint', p.origin + p.fcp - at, '/r/' + book + '/end');
  }

  // The settings pages (U wave 5): the account opened, then each page the
  // account's menu has, a click on the menu to the next page painted.
  {
    const at = Date.now();
    await page.goto(base + '/account', { waitUntil: 'load' });
    const p = await paints();
    say('settings: account, first paint', p.origin + p.fcp - at, '/account');
    const links = await page.locator('.st-side .st-link').evaluateAll(as => as.map(a => a.getAttribute('href')));
    for (const href of links.filter(h => h !== '/account')) {
      const at = Date.now();
      await page.locator(`.st-side .st-link[href="${href}"]`).first().click();
      await page.waitForLoadState('load');
      const p = await paints();
      say('click to the next screen painted: settings ' + href.slice(1), p.origin + p.fcp - at, href);
    }
  }

  // The sign-in page (U wave 0-3), opened cold by someone not signed in:
  // its own context, without the sign-in proxy's header.
  const anon = await browser.newContext({ viewport: { width: 2560, height: 1440 } });
  const signin = await anon.newPage();
  await signin.goto(base + '/signin', { waitUntil: 'load' });
  const g = await signin.evaluate(() => new Promise(done => {
    const nav = performance.getEntriesByType('navigation')[0];
    let fcp = 0;
    new PerformanceObserver(l => { for (const e of l.getEntries()) if (e.name === 'first-contentful-paint') fcp = e.startTime; })
      .observe({ type: 'paint', buffered: true });
    setTimeout(() => done({ ttfb: nav.responseStart, fcp }), 300);
  }));
  say('sign in: first byte', g.ttfb, '/signin');
  say('sign in: first paint', g.fcp, '/signin (fonts preloaded)');
  await anon.close();
} finally {
  await browser.close();
}
})().catch(e => { console.error(e); process.exit(1); });
