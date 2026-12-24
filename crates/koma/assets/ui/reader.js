// The picture reader's script (src/ui/reader.rs): a module, so it runs after
// the page is parsed. Without it the reader turns a page load at a time by
// its links; with it:
//
// - pages turn in place (keys, the tap thirds, swipes, the wheel, the
//   dock's buttons), in the book's direction: one page, two, or a strip;
//   fitted to the stage, its width or its height; zoomed by a double tap
//   or z. The next pages are decoded ahead, as far as the reading speed
//   needs;
// - the bars: a turn by key, tap or swipe hides them, a tap in the middle,
//   m or Enter brings them back; the stage is the room between them;
// - the scrubber with a preview of the page under it, the page number to
//   type (g), the thumbnails (t), the time left;
// - the settings sheet (o): mode, fit, direction, shift (s), background, kept
//   for the series on every device;
// - the tap zones shown the first time a reader opens;
// - past the last page, the end of the volume;
// - a photo set's videos (M10), in their places among the photos: one
//   plays when it is shown, the dock's scrubber becoming its own (play,
//   time, sound, loop); space plays or pauses, j and l go 5 s back or on.
//   Over it: a big play sign while it is paused, a pause sign flashed as
//   a tap starts it, and a fullscreen button in its corner; a double click
//   on it is fullscreen too.
//
// Position and settings are kept with the account: read from the page, sent
// back as they change (POST /kept).

const $ = q => document.querySelector(q);
const $$ = q => [...document.querySelectorAll(q)];
const on = (t, e, f, o) => t.addEventListener(e, f, o);
const body = document.body;
const book = body.dataset.book;
const series = body.dataset.series;
const total = +body.dataset.total;
const stage = $('.rd-stage');
const zones = $$('.rd-zone');
const range = $('.rd-range');
const track = range.parentNode;
const peek = $('.rd-peek');
const at = $('.rd-at input');
const also = $('[data-also]');
const left = $('[data-left]');
const thumbs = $('.rd-thumbs');
const sheet = $('#rd-settings');
const pill = $('.rd-pill');
const vline = $('.rd-vline');
const turns = $$('.rd-turn');
const up = '/s/' + series;
const end = '/r/' + book + '/end';

// What the account keeps: read from the page, sent back two seconds after
// the last change, and when the page is left.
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
  flushing = setTimeout(flush, 2e3);
};
on(window, 'pagehide', flush);
const keep = (k, v) => (store(k + ':' + series, v), v);

let dir = body.dataset.dir;
let mode = body.dataset.mode;
let fit = body.dataset.fit;
let shift = body.hasAttribute('data-shift');
const rtl = () => dir === 'rtl';
let n = +body.dataset.n;
let pages = null;
let view = 'single';

// A page's sources (src/copies.rs): the page itself; for a page too large
// to read on a screen, its screen copy too, which the browser takes unless
// it wants more pixels (zoom, a 4K screen). With Save-Data, the copy only.
const save = !!(navigator.connection && navigator.connection.saveData);
const P = m => pages.p[m - 1];
const isV = m => !!(pages && P(m) && P(m).v);
const N = () => pages ? pages.p.length : total;
const own = p => '/p/' + p.h + '.' + p.f;
// A copy, of the version its page was made with (`c`): covers and
// thumbnails from version 2 are AVIF, with a JPEG for browsers without it.
const copy = (p, kind, w, f) => '/p/' + p.h + '.' + kind + '.' + w + '.c' + p.c + '.' + (f || 'jpg');
// Whether this browser shows AVIF (10-bit, as thumbnails are): a 1×1 one
// decoded once. Until it answers, thumbnails are taken as JPEG.
let avif = false;
{
  const probe = new Image();
  probe.onload = () => { avif = probe.width === 1; };
  probe.src = 'data:image/avif;base64,AAAAHGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZgAAAOltZXRhAAAAAAAAACFoZGxyAAAAAAAAAABwaWN0AAAAAAAAAAAAAAAAAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAAQ0AAAAYAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGhpcHJwAAAASWlwY28AAAAUaXNwZQAAAAAAAAABAAAAAQAAAA5waXhpAAAAAAEKAAAADGF2MUOBAFwAAAAAE2NvbHJuY2x4AAIAAgAGgAAAABdpcG1hAAAAAAAAAAEAAQQBAoMEAAAAIG1kYXQSAAoHGAAGuBAQNTILGUYhiaZoJJA/q6A=';
}
// A page browsers cannot show (JPEG XL, HEIC, BMP): its copy stands in for it.
const itself = p => ['jpg', 'png', 'webp', 'gif', 'avif'].includes(p.f) || !p.s;
const srcset = p => {
  if (p.v) return '';
  if (!p.s) return own(p) + ' ' + p.w + 'w';
  const set = [copy(p, 'screen', p.s[0]) + ' ' + p.s[0] + 'w'];
  if (!save && itself(p)) set.push(own(p) + ' ' + p.w + 'w');
  return set.join(', ');
};
// The smallest picture of a page, for thumbnails and the scrubber: its
// thumbnail; the page itself while it has none (made yet, or needed).
const small = p => {
  if (p.v && !p.t) return '';
  if (p.t) return copy(p, 'thumb', p.t, avif && p.c >= 2 ? 'avif' : 'jpg');
  return p.s ? copy(p, 'screen', p.s[0]) : own(p);
};
// A video's place on the stage (M10): its own file, played as it is.
const vsrc = p => '/v/' + p.h + '.' + p.f;
const film = m => {
  const p = P(m);
  const v = document.createElement('video');
  v.playsInline = true;
  v.preload = 'metadata';
  if (p.w) { v.width = p.w; v.height = p.ht; }
  v.dataset.n = m;
  v.setAttribute('aria-label', 'Video ' + m + ', ' + p.n);
  // Its first key frame, once the worker made its thumbnail.
  if (p.t) v.poster = small(p);
  v.src = vsrc(p);
  return v;
};
// Page m's picture, its size known before it loads; no source yet.
const image = (m, sizes) => {
  if (isV(m)) return film(m);
  const p = P(m);
  const im = new Image();
  im.sizes = sizes;
  im.width = p.w;
  im.height = p.ht;
  im.alt = 'Page ' + m;
  im.dataset.n = m;
  im.draggable = false;
  return im;
};
const wide = m => isV(m) || P(m).w > P(m).ht * 1.2;
const tall = m => !isV(m) && P(m).ht >= P(m).w * 3;

// Pages made ahead: each decoded before it is needed, so a turn only swaps
// it in. Single and double pages; the strip loads as it scrolls.
const made = new Map();
const sizes = (m, two) => {
  const w = (two ? 50 : 100) + 'vw';
  const h = (100 * P(m).w / P(m).ht).toFixed(1) + 'vh';
  return fit === 'width' ? w : fit === 'height' ? h : 'min(' + w + ', ' + h + ')';
};
const key = m => m + (view === 'double' ? 'd' : 's');
const make = m => {
  let e = made.get(key(m));
  if (!e && isV(m)) {
    e = { im: film(m), ready: Promise.resolve() };
    made.set(key(m), e);
  }
  if (!e) {
    const im = image(m, sizes(m, view === 'double'));
    im.fetchPriority = 'low';
    im.srcset = srcset(P(m));
    e = { im, ready: im.decode().catch(() => {}) };
    made.set(key(m), e);
  }
  return e;
};

// Double pages: the cover alone, then pairs; a wide page (a spread
// already) alone, the pairs starting again after it. The shift moves every
// pair by one page.
let groups = [];
const pair = () => {
  groups = [];
  let i = 1;
  if (!shift) { groups.push([1]); i = 2; }
  while (i <= N()) {
    if (i === N() || wide(i) || wide(i + 1)) { groups.push([i]); i++; } else { groups.push([i, i + 1]); i += 2; }
  }
};
const group = m => groups.findIndex(g => g.includes(m));
const shownNow = () => (view === 'double' && groups.length ? groups[group(n)] : [n]);

// Reading speed: the last few times between turns (pauses over a minute
// left out). Ahead: enough for two seconds, 2 to 8 pages.
const times = [];
let turned = performance.now();
const pace = () => (times.length >= 3 ? times.reduce((a, b) => a + b) / times.length : 18e3);
const ahead = () => (times.length ? Math.min(8, Math.max(2, Math.ceil(2000 / pace()))) : 3);
const prefetch = by => {
  const k = ahead();
  let want = [];
  if (view === 'double') {
    const g = group(n);
    for (let i = -1; i <= k; i++) want.push(...(groups[g + by * i] || []));
  } else {
    want = [n - by];
    for (let i = 0; i <= k; i++) want.push(n + by * i);
  }
  const wanted = new Set();
  for (const m of want) {
    if (m < 1 || m > N()) continue;
    wanted.add(key(m));
    make(m);
  }
  for (const k of made.keys()) if (!wanted.has(k)) made.delete(k);
};

// "84 pages left · ~25 min", from the reading speed (18 s a page until it
// is known).
const minutes = ms => {
  const m = Math.max(1, Math.round(ms / 6e4));
  return m < 60 ? m + ' min' : Math.floor(m / 60) + ' h' + (m % 60 ? ' ' + (m % 60) + ' min' : '');
};
const timeLeft = last => {
  const rest = N() - last;
  left.textContent = rest ? rest + (rest === 1 ? ' page' : ' pages') + ' left · ~' + minutes(rest * pace()) : 'Last page';
};

// Where the page is now: the number, the scrubber, the URL, the position.
const href = m => (m < 1 ? up : m > N() ? end : '/r/' + book + '/' + m);
let pillWait;
const shown = m => {
  n = m;
  const list = shownNow();
  const last = list[list.length - 1];
  at.value = list[0];
  also.textContent = list.length > 1 ? '–' + last : '';
  range.value = m;
  range.style.setProperty('--p', (N() > 1 ? (100 * (m - 1)) / (N() - 1) : 100) + '%');
  document.title = document.title.replace(/· \d+\/\d+ ·/, '· ' + m + '/' + N() + ' ·');
  history.replaceState(null, '', '/r/' + book + '/' + m);
  store('pos:' + book, last);
  timeLeft(last);
  for (const a of turns) {
    const step = +a.dataset.step;
    a.href = href(step > 0 ? last + 1 : list[0] - 1);
  }
  if (last >= N() && !$('link[rel=prefetch][href="' + end + '"]')) {
    const l = document.createElement('link');
    l.rel = 'prefetch';
    l.href = end;
    document.head.append(l);
  }
  if (!body.classList.contains('open') && view !== 'strip') {
    pill.textContent = list.join('–') + ' / ' + N();
    pill.classList.add('on');
    clearTimeout(pillWait);
    pillWait = setTimeout(() => pill.classList.remove('on'), 1200);
  }
  mark();
};

// A page larger than the stage (fit width or height, zoom) is read from its
// start: the top; the left, or the right in right-to-left books. Going
// back, from its end.
const start = by => {
  const back = by < 0;
  stage.scrollTo(fit === 'height' && rtl() !== back ? stage.scrollWidth : 0, fit === 'width' && back ? stage.scrollHeight : 0);
};
const room = by => {
  if (fit === 'width') return by > 0 ? stage.scrollTop + stage.clientHeight < stage.scrollHeight - 2 : stage.scrollTop > 0;
  if (fit !== 'height') return false;
  const toLeft = (by > 0) === rtl();
  return toLeft ? stage.scrollLeft > 0 : stage.scrollLeft + stage.clientWidth < stage.scrollWidth - 2;
};
const show = (m, by) => {
  const now = performance.now();
  if (now - turned < 6e4) { times.push(now - turned); if (times.length > 5) times.shift(); }
  turned = now;
  if (view === 'double') m = groups[group(m)][0];
  const list = view === 'double' ? groups[group(m)] : [m];
  const ims = list.map(i => { const e = make(i); e.im.fetchPriority = 'high'; return e.im; });
  zoom(false);
  stopFilms();
  stage.replaceChildren(...ims);
  shown(list[0]);
  player();
  if (fit !== 'page') start(by);
  prefetch(by);
};

// The bars: shown or hidden; hidden, the sheet and thumbnails go too.
const bars = open => {
  open = open ?? !body.classList.contains('open');
  body.classList.toggle('open', open);
  if (!open) { settings(false); thumbsOn(false); }
};

// Forward or back, past the last page to the end of the volume, before the
// first to the series. Before the pages are known, the page's own links.
// `stay`: from the dock, which keeps the bars.
const turn = (by, stay) => {
  if (hinting()) return;
  // Pinched in (phones): the finger pans, it does not turn.
  if (window.visualViewport && visualViewport.scale > 1.05) return;
  if (!stay) bars(false);
  if (zoomed) zoom(false);
  if (!pages) {
    const rel = $(by > 0 ? 'link[rel=next]' : 'link[rel=prev]');
    location.href = rel ? rel.href : by > 0 ? end : up;
    return;
  }
  if (view === 'strip') {
    if (by > 0 && stage.scrollTop + stage.clientHeight >= stage.scrollHeight - 2) { location.href = end; return; }
    stage.scrollBy({ top: by * stage.clientHeight * 0.9 });
    return;
  }
  if (room(by)) {
    if (fit === 'width') stage.scrollBy(0, by * stage.clientHeight * 0.9);
    else stage.scrollBy((by > 0) === rtl() ? -stage.clientWidth * 0.9 : stage.clientWidth * 0.9, 0);
    return;
  }
  let m;
  if (view === 'double') {
    const g = groups[group(n) + by];
    m = g && g[0];
  } else m = n + by;
  if (!m || m < 1 || m > N()) { location.href = by > 0 ? end : up; return; }
  show(m, by);
};
const go = m => {
  m = Math.min(N(), Math.max(1, m | 0));
  if (!pages) { location.href = '/r/' + book + '/' + m; return; }
  if (view === 'strip') stage.children[m - 1].scrollIntoView();
  else show(m, m < n ? -1 : 1);
};

// Zoom (a double tap or click, or z): twice the size, sharper pictures,
// the spot tapped kept under the finger; panned by scrolling or dragging;
// out again the same way, on Escape or a turn. Zoomed, the wheel and a
// pinch zoom further in or out (1 to 8 times the fitted size); a pinch
// zooms in from the fitted page too, and out of zoom below it.
let zoomed = false;
let scale = 1;
let fitted = [];
const zoomIms = () => [...stage.querySelectorAll('img')];
// The pictures `s` times their fitted size, the point (x, y) on screen
// kept where it is.
const scaleTo = (s, x, y) => {
  const ims = zoomIms();
  if (!ims.length) return;
  const r = stage.getBoundingClientRect();
  if (x === undefined) { x = r.left + r.width / 2; y = r.top + r.height / 2; }
  const box = () => {
    const rs = ims.map(im => im.getBoundingClientRect());
    const l = Math.min(...rs.map(q => q.left)), t = Math.min(...rs.map(q => q.top));
    return { l, t, w: Math.max(...rs.map(q => q.right)) - l, h: Math.max(...rs.map(q => q.bottom)) - t };
  };
  const b = box();
  const u = (x - b.l) / b.w, v = (y - b.t) / b.h;
  scale = Math.min(8, Math.max(1, s));
  ims.forEach((im, i) => {
    const w = Math.round(fitted[i] * scale);
    im.style.width = w + 'px';
    // Sharper copies as it grows; none fetched again as it shrinks.
    if (w > (+im.dataset.zw || 0)) { im.dataset.zw = w; im.sizes = w + 'px'; }
  });
  const a = box();
  stage.scrollBy(a.l + u * a.w - x, a.t + v * a.h - y);
};
const zoom = (want, e, s = 2) => {
  if (want === zoomed || (want && view === 'strip')) return;
  zoomed = want;
  const ims = zoomIms();
  if (want) fitted = ims.map(im => im.clientWidth);
  body.classList.toggle('zoom', want);
  if (want) { scaleTo(s, e && e.clientX, e && e.clientY); return; }
  scale = 1;
  ims.forEach(im => {
    im.style.width = '';
    delete im.dataset.zw;
    im.sizes = sizes(+im.dataset.n, view === 'double');
  });
  start(1);
};
// Zoomed, the wheel zooms (out of zoom at the fitted size); so does a
// pinch on a touchpad (the wheel with Ctrl), from the fitted page too.
on(window, 'wheel', e => {
  if (view === 'strip' || !pages || !e.deltaY || (!zoomed && !(e.ctrlKey && !isV(n)))) return;
  if (e.target.closest('.rd-bar, .rd-sheet, .rd-thumbs')) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  // The same gesture, zoomed out, does not go on to turn the page.
  wheeled = e.timeStamp;
  if (!zoomed) zoom(true, e, 1);
  const s = scale * Math.exp(-e.deltaY * (e.deltaMode ? 0.05 : e.ctrlKey ? 0.01 : 0.0015));
  if (s <= 1.01 && e.deltaY > 0) zoom(false);
  else scaleTo(s, e.clientX, e.clientY);
}, { passive: false });
// A pinch with two fingers on the page (the browser's own pinch is off
// there): zooms from where it starts, around the point between them.
let pinch = null;
const spread = t => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
const middle = t => [(t[0].clientX + t[1].clientX) / 2, (t[0].clientY + t[1].clientY) / 2];
on(window, 'touchstart', e => {
  if (e.touches.length !== 2 || view === 'strip' || !pages || isV(n) || e.target.closest('.rd-bar, .rd-sheet')) return;
  if (!zoomed) zoom(true, undefined, 1);
  pinch = { d: spread(e.touches), s: scale };
}, { passive: true });
on(window, 'touchmove', e => {
  if (!pinch || e.touches.length !== 2) return;
  e.preventDefault();
  const [x, y] = middle(e.touches);
  scaleTo(pinch.s * spread(e.touches) / pinch.d, x, y);
}, { passive: false });
on(window, 'touchend', e => {
  if (!pinch || e.touches.length >= 2) return;
  pinch = null;
  // A finger lifted from a pinch is not a swipe.
  x0 = null;
  if (scale < 1.05) zoom(false);
});
// Two taps within 300 ms are a double tap; a single one does `one` after.
let tapped = -1e3;
let tapWait;
const taps = (e, one) => {
  clearTimeout(tapWait);
  if (e.timeStamp - tapped < 300) { tapped = -1e3; zoom(!zoomed, e); return; }
  tapped = e.timeStamp;
  if (one) tapWait = setTimeout(one, 300);
};
on(stage, 'pointermove', e => { if (zoomed && e.buttons && e.pointerType === 'mouse') stage.scrollBy(-e.movementX, -e.movementY); });
on(stage, 'dragstart', e => e.preventDefault());

// The scrubber: a preview of the page under it while it moves; the page
// when it is let go. One preview loads at a time: moving fast skips the
// pages passed over.
const peekIm = new Image();
let want = 0;
const peekLoad = () => {
  if (!want || (peekIm.src && !peekIm.complete)) return;
  peekIm.src = small(P(want));
  want = 0;
};
on(peekIm, 'load', peekLoad);
on(peekIm, 'error', peekLoad);
on(range, 'input', () => {
  const m = +range.value;
  range.style.setProperty('--p', (N() > 1 ? (100 * (m - 1)) / (N() - 1) : 100) + '%');
  if (!pages) return;
  if (isV(m)) {
    peek.replaceChildren('video ' + m);
  } else {
    want = m;
    peekLoad();
    peek.replaceChildren(peekIm, 'page ' + m);
  }
  peek.style.setProperty('--at', (N() > 1 ? (100 * (m - 1)) / (N() - 1) : 0) + '%');
  track.classList.add('on');
});
on(range, 'change', () => { track.classList.remove('on'); go(+range.value); });
on(range, 'pointerup', () => track.classList.remove('on'));

// The page number: typed, then Enter.
on(at.form, 'submit', e => {
  e.preventDefault();
  const m = parseInt(at.value, 10);
  if (m >= 1) go(m);
  at.blur();
});
on(at, 'focus', () => at.select());
on(at, 'blur', () => { at.value = shownNow()[0]; });

// Thumbnails (t): every page, loaded as they scroll into the row; the dock
// grows over them, the page makes room.
// Thumbnails: in the top bar, or on a phone in the dock.
const thumbsButtons = $$('[data-thumbs]');
on(thumbs, 'click', e => {
  const a = e.target.closest('a');
  if (a) { e.preventDefault(); go(+a.dataset.n); }
});
const mark = () => {
  if (thumbs.hidden) return;
  const list = shownNow();
  for (const a of thumbs.children) {
    const m = +a.dataset.n;
    a.toggleAttribute('aria-current', list.includes(m));
    a.classList.toggle('ahead', m > list[list.length - 1]);
  }
  const here = thumbs.children[list[0] - 1];
  if (here) here.scrollIntoView({ block: 'nearest', inline: 'center' });
};
// The row's own scroller: a handle as wide as the share in view, dragged
// or clicked to; the wheel scrolls the row sideways.
const thumbTrack = $('.rd-thumbs-track');
const thumbHandle = thumbTrack && thumbTrack.firstElementChild;
const thumbsReversed = () => thumbs.classList.contains('rtl');
const thumbsRoom = () => Math.max(thumbs.scrollWidth - thumbs.clientWidth, 0);
// How far thumbsAlong, 0 to 1 from the start of the row as it reads (a thumbsReversed
// row scrolls from its right end, with scrollLeft at 0 there and negative).
const thumbsAlong = () => {
  const r = thumbsRoom();
  if (!r) return 0;
  const l = Math.abs(thumbs.scrollLeft) / r;
  return thumbsReversed() ? 1 - l : l;
};
const placeHandle = () => {
  if (!thumbTrack || thumbs.hidden) return;
  const r = thumbsRoom();
  thumbTrack.style.visibility = r ? '' : 'hidden';
  const share = thumbs.clientWidth / thumbs.scrollWidth;
  const w = Math.max(share * thumbTrack.clientWidth, 32);
  thumbHandle.style.width = w + 'px';
  thumbHandle.style.left = thumbsAlong() * (thumbTrack.clientWidth - w) + 'px';
};
const thumbsScrollTo = f => {
  f = Math.min(Math.max(f, 0), 1);
  thumbs.scrollLeft = thumbsReversed() ? -(1 - f) * thumbsRoom() : f * thumbsRoom();
};
if (thumbTrack) {
  on(thumbs, 'scroll', placeHandle, { passive: true });
  on(window, 'resize', placeHandle);
  on(thumbs, 'wheel', e => {
    if (Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return;
    e.preventDefault();
    thumbs.scrollLeft += e.deltaY;
  }, { passive: false });
  let thumbGrab = null;
  const at = e => {
    const box = thumbTrack.getBoundingClientRect();
    const w = thumbHandle.offsetWidth;
    return (e.clientX - box.left - thumbGrab) / Math.max(box.width - w, 1);
  };
  on(thumbTrack, 'pointerdown', e => {
    const h = thumbHandle.getBoundingClientRect();
    // On the thumbHandle: dragged from where it was taken; else it centres there.
    thumbGrab = e.target === thumbHandle ? e.clientX - h.left : h.width / 2;
    thumbTrack.setPointerCapture(e.pointerId);
    thumbTrack.classList.add('dragging');
    thumbsScrollTo(at(e));
  });
  on(thumbTrack, 'pointermove', e => { if (thumbGrab !== null) thumbsScrollTo(at(e)); });
  const thumbDrop = () => { thumbGrab = null; thumbTrack.classList.remove('dragging'); };
  on(thumbTrack, 'pointerup', thumbDrop);
  on(thumbTrack, 'pointercancel', thumbDrop);
}
const thumbsOn = want => {
  want = want ?? thumbs.hidden;
  if (want && !pages) return;
  thumbs.hidden = !want;
  if (thumbTrack) thumbTrack.hidden = !want;
  body.classList.toggle('thumbs', want);
  thumbsButtons.forEach(b => b.setAttribute('aria-pressed', want));
  if (!want) return;
  bars(true);
  if (!thumbs.childElementCount) {
    thumbs.innerHTML = pages.p.map((p, i) => {
      const m = i + 1;
      if (p.v) return '<a class="rd-vthumb" href="/r/' + book + '/' + m + '" data-n=' + m + ' aria-label="Video ' + m + '"><i' + (p.t ? ' style="background-image:url(' + small(p) + ')"' : '') + '>▶</i><span>' + m + '</span></a>';
      return '<a href="/r/' + book + '/' + m + '" data-n=' + m + '><img loading=lazy src="' + small(p) + '" width=' + p.w + ' height=' + p.ht + ' alt=""><span>' + m + '</span></a>';
    }).join('');
  }
  mark();
  placeHandle();
};
thumbsButtons.forEach(b => on(b, 'click', () => thumbsOn()));

// The settings sheet.
const settingsButton = $('[data-settings]');
const settings = want => {
  want = want ?? sheet.hidden;
  sheet.hidden = !want;
  body.classList.toggle('sheet-open', want);
  settingsButton.setAttribute('aria-expanded', want);
  if (want) { bars(true); sheet.querySelector('[aria-pressed=true], button').focus({ preventScroll: true }); }
};
on(settingsButton, 'click', () => settings());
on(sheet.querySelector('[data-close]'), 'click', () => { settings(false); settingsButton.focus(); });
const marks = () => {
  for (const b of sheet.querySelectorAll('button[data-set]')) {
    const v = { mode, fit, dir, bg: body.dataset.bg }[b.dataset.set];
    b.setAttribute('aria-pressed', b.value === v);
  }
  sheet.querySelector('input[data-set=shift]').checked = shift;
};
on(sheet, 'click', e => {
  const b = e.target.closest('button[data-set]');
  if (!b) return;
  const k = b.dataset.set;
  if (k === 'mode') mode = keep('mode', b.value);
  else if (k === 'fit') fit = keep('fit', b.value);
  else if (k === 'dir') dir = keep('dir', b.value);
  else if (k === 'bg') body.dataset.bg = keep('bg', b.value);
  if (k === 'bg') marks(); else relayout();
});
const flip = () => { shift = keep('shift', shift ? 0 : 1) === 1; };
on(sheet.querySelector('input[data-set=shift]'), 'change', () => { flip(); relayout(); });

// The end of the strip and the time left in it: how far down.
const stripProgress = () => {
  const max = stage.scrollHeight - stage.clientHeight;
  const p = max > 0 ? Math.min(1, stage.scrollTop / max) : 1;
  const pct = Math.round(p * 100) + '%';
  $('[data-percent]').textContent = pct;
  $('.rd-progress .bar').style.setProperty('--p', Math.round(p * 100));
  vline.style.setProperty('--p', pct);
  const rest = Math.max(0, N() - n);
  $('[data-left-strip]').textContent = rest ? '~' + minutes(rest * Math.min(pace(), 8e3)) + ' left' : 'The end';
};

// The strip: every page in one column; only those near the view hold their
// picture, and the URL follows the page at the top.
let strip = null;
const stripOn = () => {
  if (strip) strip.disconnect();
  const cam = new IntersectionObserver(es => {
    for (const { target: im, isIntersecting: near } of es) {
      if (im.tagName === 'VIDEO') { if (!near) im.pause(); continue; }
      if (near) { if (!im.srcset) im.srcset = srcset(P(+im.dataset.n)); } else if (im.srcset) im.removeAttribute('srcset');
    }
  }, { root: stage, rootMargin: '200% 0px' });
  const top = new IntersectionObserver(es => {
    for (const e of es) if (e.isIntersecting) shown(+e.target.dataset.n);
  }, { root: stage, rootMargin: '0px 0px -95% 0px' });
  const ims = pages.p.map((p, i) => {
    const im = image(i + 1, 'min(100vw, 800px)');
    if (p.v) { im.preload = 'none'; im.controls = true; }
    cam.observe(im);
    top.observe(im);
    return im;
  });
  stage.replaceChildren(...ims);
  ims[n - 1].scrollIntoView();
  strip = { disconnect: () => { cam.disconnect(); top.disconnect(); } };
  stripProgress();
};
on(stage, 'scroll', () => { if (view === 'strip') stripProgress(); }, { passive: true });

// The mode in use: as chosen for the series, or by itself: a strip when
// most pages are tall strips, else one page.
const relayout = () => {
  body.dataset.dir = dir;
  body.dataset.mode = mode;
  body.dataset.fit = fit;
  body.toggleAttribute('data-shift', shift);
  marks();
  links();
  if (!pages) return;
  const tallMost = pages.p.filter((_, i) => tall(i + 1)).length > N() / 2;
  view = mode === 'auto' ? (tallMost ? 'strip' : 'single') : mode;
  body.classList.toggle('in-strip', view === 'strip');
  stage.classList.toggle('two', view === 'double');
  zoom(false);
  for (const f of ['width', 'height']) body.classList.toggle('fit-' + f[0], fit === f && view !== 'strip');
  if (strip && view !== 'strip') { strip.disconnect(); strip = null; stage.scrollTo(0, 0); }
  if (view === 'strip') thumbsOn(false);
  made.clear();
  // The page the HTML came with stays on screen: no second fetch.
  const vd = $('#vd');
  if (vd) {
    vd.removeAttribute('id');
    vd.controls = false;
    vd.dataset.n = n;
    if (view !== 'strip') made.set(n + (view === 'double' ? 'd' : 's'), { im: vd, ready: Promise.resolve() });
  }
  const first = $('#pg');
  if (first && view === 'single' && fit === 'page') {
    first.removeAttribute('id');
    first.dataset.n = n;
    made.set(n + 's', { im: first, ready: Promise.resolve() });
  }
  if (view === 'strip') stripOn();
  else { pair(); show(n, 1); }
  range.max = N();
};

// Left and right follow the direction: in right-to-left books the left
// third, the left button and the left arrow go forward.
const links = () => {
  const [l, , r] = zones;
  const fwd = rtl() ? l : r;
  const back = rtl() ? r : l;
  const shown = shownNow();
  fwd.href = href(shown[shown.length - 1] + 1);
  back.href = href(shown[0] - 1);
  for (const [a, f] of [[fwd, true], [back, false]]) {
    a.dataset.turn = f ? 1 : -1;
    a.classList.toggle('fwd', f);
    a.querySelector('b').textContent = f ? 'Next page' : 'Previous page';
    a.querySelector('.dim').textContent = 'tap · ' + ((a === l) ? '← · swipe right' : '→ · swipe left');
  }
  const [tl, tr] = turns;
  for (const [a, f] of [[tl, rtl()], [tr, !rtl()]]) {
    a.dataset.step = f ? 1 : -1;
    a.setAttribute('aria-label', f ? 'Next page' : 'Previous page');
    a.querySelector('.rd-turn-word').textContent = f ? 'Next' : 'Previous';
  }
  stage.classList.toggle('rtl', rtl());
  thumbs.classList.toggle('rtl', rtl());
  range.parentNode.parentNode.dir = dir;
  const [kn, kb] = $$('.rd-keys kbd');
  if (kn) { kn.textContent = rtl() ? '←' : '→'; kb.textContent = rtl() ? '→' : '←'; }
};

// The tap zones, shown the first time a reader opens: any tap or key puts
// them away first.
const hinting = () => body.classList.contains('hint');
if (hinting()) store('seen', 1);
const unhint = e => {
  if (!hinting()) return false;
  body.classList.remove('hint');
  if (e) e.preventDefault();
  return true;
};

zones.forEach(a => on(a, 'click', e => {
  e.preventDefault();
  // Tapped or clicked: no focus ring left on the page (keys keep it).
  if (e.detail) a.blur();
  if (unhint()) return;
  if (a.hasAttribute('data-bars')) {
    if (film0()) {
      // A click plays or pauses; a second within 300 ms puts that back
      // and goes fullscreen (or out of it).
      playPause(true);
      if (e.timeStamp - vtapped < 300) { vtapped = -1e3; vfull(); } else vtapped = e.timeStamp;
      return;
    }
    taps(e, () => bars());
    return;
  }
  // With the bars open, a tap on the page only puts them away.
  if (body.classList.contains('open')) { bars(false); return; }
  turn(+a.dataset.turn);
}));
turns.forEach(a => on(a, 'click', e => {
  e.preventDefault();
  turn(+a.dataset.step, true);
}));
// In the strip a tap anywhere shows or hides the bars; zoomed, a double tap
// zooms out.
on(stage, 'click', e => { if (unhint()) return; if (view === 'strip') bars(); else if (zoomed) taps(e); });

// Fullscreen (f, or the button), where the browser can: a desktop, a
// tablet, an Android phone (docs/UI/reader/Fullscreen.html). Going in puts
// the bars away, says once how to bring them back, and keeps the screen
// awake. Where it cannot (Safari on an iPhone), the settings sheet says how
// to read without the browser's bars: from the Home Screen.
const fullButton = $('[data-full]');
const full = () => (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen().catch(() => {}));
fullButton.hidden = !document.fullscreenEnabled;
on(fullButton, 'click', full);
const fullHow = $('.rd-full-how');
const asApp = matchMedia('(display-mode: standalone), (display-mode: fullscreen)').matches || navigator.standalone === true;
if (fullHow) fullHow.hidden = document.fullscreenEnabled || asApp;
let awake = null;
const stayAwake = async want => {
  if (!want) { awake?.release().catch(() => {}); awake = null; return; }
  if (awake || !navigator.wakeLock) return;
  try {
    awake = await navigator.wakeLock.request('screen');
    on(awake, 'release', () => { awake = null; });
  } catch (_) { /* not allowed now (a low battery): the screen dims as usual */ }
};
// The lock goes when the page is hidden; back on screen, it is asked again.
on(document, 'visibilitychange', () => { if (document.visibilityState === 'visible' && document.fullscreenElement) stayAwake(true); });
const fullHint = () => {
  try {
    if (localStorage.getItem('koma.fullhint')) return;
    localStorage.setItem('koma.fullhint', '1');
  } catch (_) { return; }
  const p = document.createElement('p');
  p.className = 'rd-fullhint';
  p.setAttribute('role', 'status');
  p.textContent = 'Tap the middle for the bars';
  body.append(p);
  setTimeout(() => p.classList.add('gone'), 3000);
  setTimeout(() => p.remove(), 3500);
};
on(document, 'fullscreenchange', () => {
  const inside = !!document.fullscreenElement;
  fullButton.setAttribute('aria-pressed', inside);
  fullButton.setAttribute('aria-label', inside ? 'Exit fullscreen' : 'Fullscreen');
  stayAwake(inside);
  if (inside && !film0()) { bars(false); fullHint(); }
  vfullButton.setAttribute('aria-pressed', !!document.fullscreenElement);
  vfullButton.setAttribute('aria-label', document.fullscreenElement ? 'Exit fullscreen' : 'Fullscreen');
});

on(window, 'keydown', e => {
  if (e.altKey || e.ctrlKey || e.metaKey) return;
  const k = e.key;
  const t = e.target;
  if (t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) {
    if (k === 'Escape') t.blur();
    if (t.type !== 'range' && t.type !== 'checkbox') return;
  }
  if (unhint(e)) return;
  const toLeft = k === 'ArrowLeft' || k === 'h';
  const toRight = k === 'ArrowRight' || k === 'l';
  if (view === 'strip' && (k === 'ArrowDown' || k === 'ArrowUp')) return;
  if (t.type === 'range' && (toLeft || toRight)) return;
  const f = film0();
  if (f && k === ' ') playPause(true);
  else if (f && (k === 'j' || k === 'l')) f.currentTime = Math.max(0, f.currentTime + (k === 'j' ? -5 : 5));
  else if (f && k === 'v') sound(!f.muted);
  else if (toLeft || toRight) turn(toLeft === rtl() ? 1 : -1);
  else if (k === ' ' || k === 'j' || k === 'PageDown') turn(e.shiftKey ? -1 : 1);
  else if (k === 'k' || k === 'PageUp') turn(-1);
  else if (k === 'Enter' || k === 'm') bars();
  else if (k === 'Escape') {
    if (!sheet.hidden) { settings(false); settingsButton.focus(); }
    else if (zoomed) zoom(false);
    else if (!thumbs.hidden) thumbsOn(false);
    else bars(false);
  }
  else if (k === 'z') zoom(!zoomed);
  else if (k === 't') thumbsOn();
  else if (k === 'f') full();
  else if (k === 'g') { bars(true); at.focus(); }
  else if (k === 'o') settings();
  else if (k === 's' && view === 'double') { flip(); relayout(); }
  else return;
  e.preventDefault();
});
// The wheel turns a page that fits the stage (once a gesture), unless over
// the bars or the sheet; elsewhere it scrolls.
let wheeled = 0;
on(window, 'wheel', e => {
  if (view === 'strip' || zoomed || e.ctrlKey || fit !== 'page' || e.target.closest('.rd-bar, .rd-sheet') || !e.deltaY) return;
  e.preventDefault();
  if (e.timeStamp - wheeled > 300) turn(e.deltaY > 0 ? 1 : -1);
  wheeled = e.timeStamp;
}, { passive: false });
// A swipe turns like the tap on the side it starts from (not where it
// scrolls: the strip, fit height, zoom; nor on the bars or the sheet).
let x0 = null;
on(window, 'touchstart', e => {
  x0 = e.touches.length === 1 && !e.target.closest('.rd-bar, .rd-sheet') ? e.touches[0].clientX : null;
}, { passive: true });
on(window, 'touchend', e => {
  if (x0 === null || view === 'strip' || zoomed || fit === 'height') return;
  const dx = e.changedTouches[0].clientX - x0;
  x0 = null;
  if (Math.abs(dx) > 50) turn((dx > 0) === rtl() ? 1 : -1);
});
on(document, 'pointerdown', e => { if (hinting() && !e.target.closest('.rd-zone')) unhint(); });

// A photo set's videos (M10). The one shown plays, with sound unless the
// account keeps it muted (a browser that will not play sound first plays it
// muted); the dock's scrubber is its own. Turning away stops it.
const playerBox = $('.rd-player');
const seek = $('.rd-seek');
const nowEl = $('[data-now]');
const durEl = $('[data-dur]');
const loopButton = $('[data-loop]');
let looping = false;
const clock = t => {
  t = Math.max(0, Math.floor(t || 0));
  const h = Math.floor(t / 3600), m = Math.floor(t / 60) % 60, s = String(t % 60).padStart(2, '0');
  return h ? h + ':' + String(m).padStart(2, '0') + ':' + s : m + ':' + s;
};
const film0 = () => {
  const v = stage.querySelector('video');
  return v && view !== 'strip' ? v : null;
};
const stopFilms = () => { for (const v of stage.querySelectorAll('video')) v.pause(); };
const sound = on => {
  const f = film0();
  const muted = !on;
  if (f) f.muted = muted;
  body.classList.toggle('muted', muted);
  $('[data-sound]').setAttribute('aria-pressed', !muted);
  store('vmute', muted ? 1 : 0);
};
// `flash`: a tap or click did it, so the start shows: a pause sign that
// fades (stopped, the play sign stays).
const playPause = flash => {
  const f = film0();
  if (!f) return;
  if (f.paused) {
    f.play().catch(() => {});
    if (flash === true) {
      vstate.classList.remove('flash');
      void vstate.offsetWidth;
      vstate.classList.add('flash');
    }
  } else {
    vstate.classList.remove('flash');
    f.pause();
  }
};
// The box over the video: where the video is on the stage, as the stage
// and the video change size.
const vbox = $('.rd-vbox');
const vstate = $('.rd-vstate');
const vfullButton = $('[data-vfull]');
let vtapped = -1e3;
const placeBox = () => {
  const f = pages && film0();
  vbox.hidden = !f;
  if (!f) return;
  const r = f.getBoundingClientRect();
  const st = stage.getBoundingClientRect();
  const left = Math.max(r.left, st.left), top = Math.max(r.top, st.top);
  const right = Math.min(r.right, st.right), bottom = Math.min(r.bottom, st.bottom);
  Object.assign(vbox.style, {
    left: left + 'px', top: top + 'px',
    width: Math.max(0, right - left) + 'px', height: Math.max(0, bottom - top) + 'px',
  });
};
const boxWatch = new ResizeObserver(placeBox);
boxWatch.observe(stage);
let watched = null;
// Fullscreen for the video: the whole reader with the bars put away, so
// the video fills the screen; on an iPhone, which has no fullscreen for a
// page, the video's own player.
const vfull = () => {
  const f = film0();
  if (!f) return;
  if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  else if (document.fullscreenEnabled) document.documentElement.requestFullscreen().then(() => bars(false), () => {});
  else if (f.webkitEnterFullscreen) f.webkitEnterFullscreen();
};
on(vfullButton, 'click', e => { e.stopPropagation(); vfull(); });
const tick = () => {
  const f = film0();
  if (!f) return;
  const d = f.duration || 0;
  const p = d ? (100 * f.currentTime) / d : 0;
  seek.value = d ? Math.round((1000 * f.currentTime) / d) : 0;
  seek.style.setProperty('--p', p + '%');
  nowEl.textContent = clock(f.currentTime);
  durEl.textContent = clock(d);
  const b = f.buffered;
  const loaded = d && b.length ? (100 * b.end(b.length - 1)) / d : 0;
  seek.parentNode.style.setProperty('--loaded', loaded + '%');
  body.classList.toggle('playing', !f.paused);
};
const failed = f => {
  const box = document.createElement('p');
  box.className = 'rd-vfail';
  box.innerHTML = 'This browser cannot play this video. <a href="/d/' + book + '">Download the set</a>';
  f.replaceWith(box);
};
const player = () => {
  const f = film0();
  body.classList.toggle('vid', !!f);
  if (watched) boxWatch.unobserve(watched);
  watched = f;
  placeBox();
  if (!f) { body.classList.remove('playing'); return; }
  boxWatch.observe(f);
  // Until it has tried to start, no play sign: it is about to play.
  vbox.classList.add('wait');
  const tried = () => vbox.classList.remove('wait');
  f.loop = looping;
  if (!f.dataset.wired) {
    f.dataset.wired = 1;
    for (const ev of ['timeupdate', 'progress', 'play', 'pause', 'loadedmetadata', 'durationchange']) on(f, ev, tick);
    on(f, 'error', () => failed(f));
    on(f, 'click', () => playPause(true));
    on(f, 'loadedmetadata', placeBox);
  }
  f.muted = kept.vmute === '1';
  body.classList.toggle('muted', f.muted);
  $('[data-sound]').setAttribute('aria-pressed', !f.muted);
  tick();
  f.play().then(tried, () => {
    // Sound needs a gesture first in some browsers: muted, then.
    if (f.muted) { tried(); return; }
    f.muted = true;
    body.classList.add('muted');
    f.play().then(tried, tried);
  });
};
on($('[data-play]'), 'click', () => playPause());
on($('[data-sound]'), 'click', () => { const f = film0(); sound(f ? f.muted : true); });
on(loopButton, 'click', () => {
  looping = !looping;
  loopButton.setAttribute('aria-pressed', looping);
  const f = film0();
  if (f) f.loop = looping;
});
on(seek, 'input', () => {
  const f = film0();
  if (f && f.duration) f.currentTime = (f.duration * seek.value) / 1000;
});

timeLeft(n);
// The book's pages, and a photo set's videos in their places; then the
// mode, and the next pages made ahead.
fetch('/b/' + book).then(r => (r.ok ? r.json() : null)).then(j => {
  if (!j) return;
  const vids = (j.vid || []).map(v => Object.assign({ v: 1 }, v));
  if (vids.length) {
    const items = [];
    let k = 0;
    j.p.forEach((p, i) => {
      while (k < vids.length && vids[k].at <= i) items.push(vids[k++]);
      items.push(p);
    });
    while (k < vids.length) items.push(vids[k++]);
    j.p = items;
  }
  pages = j;
  relayout();
}).catch(() => {});
