// The EPUB reader's script (src/ui/epub.rs): a module, so it runs after the
// page is parsed. The text is drawn in the account's settings from the
// start (the page carries them); without the script it reads by links.
// With it:
//
// - the text settings sheet (Aa): size, font, width, spacing, page colour,
//   justification, kept for every EPUB on the account; the same block of
//   text stays in view as they change;
// - how far through the chapter, and the time left in it;
// - the bars hide as the text scrolls on and come back as it scrolls back,
//   or on a tap; the contents (c) as a panel;
// - the chapters on the arrow keys, and on space at the end of one;
// - the position, where the book opens next time, on any device.
//
// The page allows no inline style: what is measured is set here.

const $ = q => document.querySelector(q);
const $$ = q => [...document.querySelectorAll(q)];
const on = (t, e, f, o) => t.addEventListener(e, f, o);
const body = document.body;
const book = body.dataset.book;
const n = +body.dataset.n;
const total = +body.dataset.total;
const minutes = +body.dataset.minutes || 1;
const text = $('.ep-text');
const sheet = $('#ep-text');
const toc = $('#contents');
const SIZES = [16, 17, 18, 19, 20, 22, 24, 26];

const kept = JSON.parse(document.documentElement.dataset.kept || '{}');
const sent = {};
const flush = () => {
  if (Object.keys(sent).length) navigator.sendBeacon('/kept', new URLSearchParams(sent));
  for (const k in sent) delete sent[k];
};
let flushing;
const store = (k, v) => {
  kept[k] = sent[k] = '' + v;
  clearTimeout(flushing);
  flushing = setTimeout(flush, 1e3);
};

// Each chapter's share of the bar, by its length.
for (const s of $$('.ep-segs span')) s.style.flexGrow = Math.max(1, +s.dataset.len || 1);

// The position: the chapter, and the first block of text on screen.
const blocks = $$('.ep-text :is(p,h1,h2,h3,h4,h5,h6,li,blockquote,pre,figure,img,tr,dt,dd,hr,aside)');
const atBlock = () => Math.max(0, blocks.findIndex(b => b.getBoundingClientRect().bottom > 1));
const keep = () => store('epos:' + book, n + ':' + atBlock());
// Opened from outside the book (the series, a link): where it was left.
const [c, i] = (kept['epos:' + book] || '').split(':').map(Number);
if (!location.hash && c >= 1 && c <= total) {
  if (c !== n && !document.referrer.includes('/e/' + book + '/')) location.replace(c);
  else if (c === n && blocks[i]) blocks[i].scrollIntoView();
}

// How far through the chapter, and the time left in it.
const duration = m => {
  m = Math.max(1, Math.round(m));
  return m < 60 ? m + ' min' : Math.floor(m / 60) + ' h' + (m % 60 ? ' ' + (m % 60) + ' min' : '');
};
const now = $('.ep-segs .now');
const progress = () => {
  const max = document.documentElement.scrollHeight - innerHeight;
  const p = max > 0 ? Math.min(1, Math.max(0, scrollY / max)) : 1;
  const pct = Math.round(p * 100) + '%';
  for (const e of $$('[data-pct]')) e.textContent = pct;
  if (now) now.style.setProperty('--p', pct);
  const rest = minutes * (1 - p);
  const left = $('[data-left]');
  if (left) left.textContent = p > 0.98 ? 'End of the chapter' : duration(rest) + ' left in chapter';
  const toc = $('[data-left-toc]');
  if (toc) toc.textContent = duration(rest) + ' left';
};

// The bars: hidden as the text scrolls on, back as it scrolls back.
const bars = open => body.classList.toggle('open', open ?? !body.classList.contains('open'));
let lastY = scrollY;
let kept_t;
on(window, 'scroll', () => {
  const y = scrollY;
  const end = innerHeight + y >= document.documentElement.scrollHeight - 2;
  if (Math.abs(y - lastY) > 40) {
    if (!sheet.hidden || body.classList.contains('toc-open')) { /* a panel is open: they stay */ }
    else bars(y < lastY || end || y < 40);
    lastY = y;
  }
  progress();
  clearTimeout(kept_t);
  kept_t = setTimeout(keep, 250);
}, { passive: true });
on(window, 'pagehide', () => { keep(); flush(); });
keep();
progress();

// A tap on the text (not a link, not a selection) shows or hides the bars.
on(text, 'click', e => {
  if (e.target.closest('a') || String(getSelection())) return;
  if (body.classList.contains('toc-open')) { contents(false); return; }
  if (!sheet.hidden) { settings(false); return; }
  bars();
});

// The contents: a panel (a sheet from below on a phone).
const contents = want => {
  want = want ?? !body.classList.contains('toc-open');
  body.classList.toggle('toc-open', want);
  if (location.hash === '#contents') history.replaceState(null, '', location.pathname);
  if (want) {
    settings(false);
    bars(true);
    const cur = toc.querySelector('[aria-current]');
    if (cur) cur.scrollIntoView({ block: 'center' });
  }
};
for (const a of $$('a[href="#contents"]')) on(a, 'click', e => { e.preventDefault(); contents(); });
on(toc.querySelector('[data-close]'), 'click', e => { e.preventDefault(); contents(false); });
if (location.hash === '#contents') contents(true);

// The text settings sheet.
const textButton = $('[data-text]');
const settings = want => {
  want = want ?? sheet.hidden;
  sheet.hidden = !want;
  body.classList.toggle('sheet-open', want);
  textButton.setAttribute('aria-expanded', want);
  if (want) { contents(false); bars(true); }
};
on(textButton, 'click', () => settings());
on(sheet.querySelector('[data-close]'), 'click', () => { settings(false); textButton.focus(); });

const KEYS = { efont: 'font', ewidth: 'width', espace: 'space', epage: 'page' };
const DEFAULTS = { size: '19', font: 'serif', width: 'medium', space: 'normal', page: 'night' };
const marks = () => {
  const d = body.dataset;
  for (const b of sheet.querySelectorAll('button[data-set]')) b.setAttribute('aria-pressed', d[KEYS[b.dataset.set]] === b.value);
  sheet.querySelector('input[data-set=ejustify]').checked = 'justify' in d;
  const step = SIZES.indexOf(+d.size);
  $$('.ep-steps span').forEach((s, i) => s.classList.toggle('on', i <= step));
  $('[data-px]').textContent = d.size + 'px';
  $('[data-size="-1"]').disabled = step <= 0;
  $('[data-size="1"]').disabled = step >= SIZES.length - 1;
};
// A change keeps the same block of text in view.
const change = f => {
  const b = blocks[atBlock()];
  f();
  marks();
  if (b) b.scrollIntoView();
  progress();
  keep();
};
on(sheet, 'click', e => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.dataset.set) {
    const k = b.dataset.set;
    change(() => { body.dataset[KEYS[k]] = b.value; store(k, b.value); });
  } else if (b.dataset.size) {
    change(() => {
      const at = SIZES.indexOf(+body.dataset.size);
      const size = SIZES[Math.min(SIZES.length - 1, Math.max(0, (at < 0 ? 3 : at) + +b.dataset.size))];
      body.dataset.size = size;
      store('esize', size);
    });
  } else if (b.hasAttribute('data-reset')) {
    change(() => {
      Object.assign(body.dataset, DEFAULTS);
      body.removeAttribute('data-justify');
      store('esize', DEFAULTS.size);
      for (const k in KEYS) store(k, DEFAULTS[KEYS[k]]);
      store('ejustify', 0);
    });
  }
});
on(sheet.querySelector('input[data-set=ejustify]'), 'change', e => {
  change(() => { body.toggleAttribute('data-justify', e.target.checked); store('ejustify', e.target.checked ? 1 : 0); });
});
marks();

// Fullscreen, where the browser can (not on iPhones).
const fullButton = $('[data-full]');
const full = () => (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen().catch(() => {}));
fullButton.hidden = !document.fullscreenEnabled;
on(fullButton, 'click', full);
on(document, 'fullscreenchange', () => fullButton.setAttribute('aria-pressed', !!document.fullscreenElement));

const go = rel => { const a = $('.ep-dock a[rel=' + rel + ']'); if (a) location.href = a.href; };
on(window, 'keydown', e => {
  if (e.altKey || e.ctrlKey || e.metaKey) return;
  const k = e.key;
  const t = e.target;
  if (t instanceof HTMLElement && /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName) && k !== 'Escape') return;
  const end = innerHeight + scrollY >= document.documentElement.scrollHeight - 2;
  if (k === 'ArrowRight' || k === 'l') go('next');
  else if (k === 'ArrowLeft' || k === 'h') go('prev');
  else if (((k === ' ' && !e.shiftKey) || k === 'PageDown') && end) go('next');
  else if (k === 'm' || (k === 'Enter' && !(t instanceof HTMLElement && t.closest('a, button')))) bars();
  else if (k === 'c') contents();
  else if (k === 'f') full();
  else if (k === 'Escape') {
    if (!sheet.hidden) { settings(false); textButton.focus(); } else if (body.classList.contains('toc-open')) contents(false); else bars(false);
  }
  else return;
  e.preventDefault();
});
