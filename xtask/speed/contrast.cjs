// Every theme's contrast, checked on the real pages in a real browser
// (Chromium, through Playwright): for each of the six themes, every screen
// is opened, at a desktop's size and a phone's, and every piece of text on
// it is measured against what is painted under it. Text must reach WCAG AA: 4.5:1, or 3:1 when large (24 px,
// or 18.66 px and bold). `cargo xtask budgets` runs it after the speed run
// (xtask/speed/speed.cjs), against the same server and library.
//
// What is under the text is found the way it is painted: the elements at
// the text's middle, top first, their backgrounds laid over each other until
// one is opaque. Text over a picture (a cover, a photo, a gradient) is left
// out: its contrast is the picture's. So is text that is disabled (or the
// label of a disabled choice), hidden, or a placeholder.
//
// Usage: node contrast.cjs <base URL> <sign-in header> <account>
// Prints one JSON object a line: {"theme", "page", "text", "fg", "bg",
// "ratio", "need"} for each failure, then {"checked": n, "failed": n}.
const { chromium } = require('playwright');

const [base, header, user] = process.argv.slice(2);
if (!base || !header || !user) {
  console.error('usage: node contrast.cjs <base URL> <sign-in header> <account>');
  process.exit(2);
}

const THEMES = ['afterglow', 'ember', 'moss', 'sakura', 'ink', 'paper'];

// Measures every text on the page; returns its failures and how many were
// measured. Runs in the page.
function measure() {
  const parse = s => {
    let m = s.match(/^rgba?\(([^)]+)\)$/);
    if (m) {
      const p = m[1].split(/[\s,/]+/).filter(Boolean).map(Number);
      return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1];
    }
    m = s.match(/^color\(srgb ([^)]+)\)$/);
    if (m) {
      const p = m[1].split(/[\s/]+/).filter(Boolean).map(Number);
      return [p[0] * 255, p[1] * 255, p[2] * 255, p.length > 3 ? p[3] : 1];
    }
    return null;
  };
  const over = (top, under) => {
    const a = top[3];
    return [0, 1, 2].map(i => top[i] * a + under[i] * (1 - a)).concat(1);
  };
  const lum = c => {
    const [r, g, b] = c.slice(0, 3).map(v => {
      v /= 255;
      return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => {
    const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
    return (x + 0.05) / (y + 0.05);
  };
  const hex = c => '#' + c.slice(0, 3).map(v => Math.round(v).toString(16).padStart(2, '0')).join('');
  const opacity = el => {
    let o = 1;
    for (let e = el; e && e.nodeType === 1; e = e.parentElement) o *= Number(getComputedStyle(e).opacity);
    return o;
  };
  const pictured = el => ['IMG', 'PICTURE', 'VIDEO', 'CANVAS', 'svg', 'IFRAME'].includes(el.tagName);

  // What is painted under the point (x, y), below `el`'s text: null when
  // it is a picture.
  const under = (el, x, y) => {
    const stack = document.elementsFromPoint(x, y);
    const layers = [];
    // Only the elements from the text's own element down: those above it
    // (a sheet's shadow, an overlay) would hide it, and are another text's.
    const from = stack.indexOf(el);
    for (const e of from < 0 ? stack : stack.slice(from)) {
      if (pictured(e)) return null;
      const s = getComputedStyle(e);
      if (s.backgroundImage !== 'none') return null;
      const c = parse(s.backgroundColor);
      if (c && c[3] > 0) {
        const o = opacity(e);
        layers.push([c[0], c[1], c[2], c[3] * o]);
        if (c[3] * o >= 0.999) break;
      }
      if (s.backdropFilter && s.backdropFilter !== 'none' && c && c[3] > 0.5) break;
    }
    // The canvas under everything: the page's own background.
    let bg = parse(getComputedStyle(document.documentElement).backgroundColor);
    if (!bg || bg[3] < 1) bg = parse(getComputedStyle(document.body).backgroundColor) || [255, 255, 255, 1];
    if (bg[3] < 1) bg = over(bg, [255, 255, 255, 1]);
    for (const l of layers.reverse()) bg = over(l, bg);
    return bg;
  };

  const fails = [];
  let checked = 0;
  const seen = new Set();
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const text = n.textContent.trim();
    if (!text) continue;
    const el = n.parentElement;
    if (!el || seen.has(el)) continue;
    seen.add(el);
    if (el.closest('[hidden], [aria-hidden="true"], :disabled, [aria-disabled="true"], label:has(:disabled), script, style, noscript, template, option, .sr-only, .visually-hidden')) continue;
    const s = getComputedStyle(el);
    if (s.visibility !== 'visible' || s.display === 'none') continue;
    const range = document.createRange();
    range.selectNodeContents(n);
    const rects = [...range.getClientRects()].filter(r => r.width > 1 && r.height > 1);
    if (!rects.length) continue;
    let r = rects[0];
    if (r.bottom < 0 || r.top > innerHeight || r.right < 0 || r.left > innerWidth) {
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const again = [...range.getClientRects()].filter(q => q.width > 1 && q.height > 1);
      if (!again.length) continue;
      r = again[0];
      if (r.bottom < 0 || r.top > innerHeight || r.right < 0 || r.left > innerWidth) continue;
    }
    // Clipped away (a name cut with "…" still shows its start).
    const x = Math.min(r.left + Math.min(r.width / 2, 8), innerWidth - 1);
    const y = r.top + r.height / 2;
    const top = document.elementFromPoint(x, y);
    if (!top || !(top === el || el.contains(top) || top.contains(el))) continue;
    const bg = under(el, x, y);
    if (!bg) continue;
    let fg = parse(s.color);
    if (!fg) continue;
    fg = [fg[0], fg[1], fg[2], fg[3] * opacity(el)];
    const shown = over(fg, bg);
    const size = parseFloat(s.fontSize);
    const large = size >= 24 || (size >= 18.66 && Number(s.fontWeight) >= 700);
    const need = large ? 3 : 4.5;
    const got = ratio(shown, bg);
    checked++;
    if (got + 0.005 < need) {
      const where = el.className && typeof el.className === 'string' ? '.' + el.className.trim().split(/\s+/).join('.') : '';
      fails.push({ text: text.slice(0, 40), el: el.tagName.toLowerCase() + where, fg: hex(shown), bg: hex(bg), ratio: Math.round(got * 100) / 100, need });
    }
  }
  return { fails, checked };
}

(async () => {
  const browser = await chromium.launch();
  const context = await browser.newContext({
    viewport: { width: 1600, height: 1000 },
    extraHTTPHeaders: { [header]: user },
    reducedMotion: 'reduce',
  });
  const page = await context.newPage();
  const go = async path => {
    await page.goto(base + path, { waitUntil: 'load' });
    await page.waitForTimeout(150);
  };

  // The screens, found by following links from the library like a reader.
  await go('/');
  // The first link matching `sel`, or null at once (a locator would wait
  // for one to appear).
  const href = sel => page.evaluate(sel => {
    const a = document.querySelector(sel);
    return a && a.getAttribute('href');
  }, sel);
  const pages = ['/', '/l/Library?view=table', '/l/Library?show=unread', '/recent', '/collections'];
  const add = p => { if (p && !pages.includes(p)) pages.push(p); };
  const series = await href('a[href^="/s/"]');
  add(series);
  if (series) {
    await go(series);
    add(series + '?select');
    add(await href('a[href^="/r/"]'));
    const id = series.split('/')[2];
    for (const p of ['/move?s=' + id, '/naming?s=' + id, '/add?s=' + id]) add(p);
    add(await href('a.menu-item[href^="/details?"]'));
  }
  // Every other library, and in each a collection and a series (a cosplay
  // set, an EPUB's series and its reader).
  await go('/');
  const libraries = await page.locator('a[href^="/l/"]').evaluateAll(as => [...new Set(as.map(a => a.getAttribute('href')).filter(h => !h.includes('?')))]);
  for (const l of libraries) {
    await go(l);
    add(l);
    add(await href('a[href*="?c="]'));
    const s = await href('a[href^="/s/"]');
    add(s);
    if (s) {
      await go(s);
      add(await href('a[href^="/e/"]'));
    }
  }
  const word = 'star';
  add('/search?q=' + word);
  for (const p of ['/settings', '/account', '/appearance', '/reading', '/libraries', '/users', '/jobs', '/trash', '/uploads', '/updates', '/takeout', '/fixup', '/l/Library?select']) add(p);
  const reader = pages.find(p => p.startsWith('/r/'));
  if (reader) add(reader.split('/').slice(0, 3).join('/') + '/end');

  const anon = await browser.newContext({ viewport: { width: 1600, height: 1000 } });
  const gate = await anon.newPage();

  let checked = 0;
  let failed = 0;
  const report = (theme, path, r) => {
    checked += r.checked;
    // One line per kind of failure on a page: the same pair of colours on
    // the same element is one fault.
    const kinds = new Map();
    for (const f of r.fails) {
      const k = f.el + f.fg + f.bg;
      if (!kinds.has(k)) kinds.set(k, f);
    }
    for (const f of kinds.values()) {
      failed++;
      console.log(JSON.stringify({ theme, page: path, ...f }));
    }
  };
  // Each theme at a desktop's size, then at a phone's (where the sidebar is
  // a drawer, the search fills the screen and some screens have tabs).
  const phone = await browser.newContext({
    viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 1,
    extraHTTPHeaders: { [header]: user }, reducedMotion: 'reduce',
  });
  const sizes = [['', page], [' (phone)', await phone.newPage()]];
  for (const theme of THEMES) {
    await go('/');
    await page.evaluate(t => fetch('/theme', {
      method: 'POST', headers: { 'X-Koma-Fetch': '1', 'Content-Type': 'application/x-www-form-urlencoded' },
      body: 'theme=' + t,
    }), theme);
    for (const [size, p] of sizes) {
      for (const path of pages) {
        // The readers are dark in every theme: measured once.
        if (theme !== THEMES[0] && /^\/(r|e)\//.test(path)) continue;
        await p.goto(base + path, { waitUntil: 'load' });
        await p.waitForTimeout(150);
        report(theme, path + size, await p.evaluate(measure));
      }
      // The quick search panel, open with results.
      await p.goto(base + '/', { waitUntil: 'load' });
      await p.keyboard.press('/');
      await p.keyboard.type(word);
      await p.waitForTimeout(500);
      report(theme, '/ (quick search)' + size, await p.evaluate(measure));
    }
    // The theme is the account's: the sign-in page has the default one.
    if (theme === THEMES[0]) {
      await gate.goto(base + '/signin', { waitUntil: 'load' });
      report(theme, '/signin', await gate.evaluate(measure));
    }
  }
  // Leave the account as it was found.
  await go('/');
  await page.evaluate(() => fetch('/theme', {
    method: 'POST', headers: { 'X-Koma-Fetch': '1', 'Content-Type': 'application/x-www-form-urlencoded' },
    body: 'theme=afterglow',
  }));
  console.log(JSON.stringify({ checked, failed, pages: pages.length + 2, themes: THEMES.length, sizes: sizes.length }));
  await browser.close();
})().catch(e => { console.error(e); process.exit(1); });
