// The library's script (src/ui/library.rs): a module, so it runs after the
// page is parsed. The grid scrolls on without end; without this script its
// chunks are pages with a link to the next, which is what this follows.
//
// - Near the end, the next chunk (the pager's next link) is fetched and its
//   covers appended; the pager is swapped for the new one.
// - The camera: a cover far from view keeps only its box, at the height
//   every tile has (measured once), and its contents wait in memory; the
//   page stays as light however far the library goes. Covers are cached
//   for good, so coming back costs no network.
// - The URL follows the chunk at the top of the view once scrolling stops,
//   so reload and back come back there.

const grid = document.querySelector('.covers[data-scroll]');
if (grid && 'IntersectionObserver' in window) {
  const away = new Map();
  let height = 0;
  addEventListener('resize', () => {
    height = 0;
    for (const c of away.keys()) c.style.height = '';
  });
  const cam = new IntersectionObserver(es => {
    for (const { target: c, isIntersecting: near } of es) {
      if (near) {
        if (away.has(c)) {
          c.innerHTML = away.get(c);
          away.delete(c);
          c.style.height = '';
        }
      } else if (!away.has(c)) {
        height ||= grid.firstElementChild.offsetHeight;
        away.set(c, c.innerHTML);
        c.textContent = '';
        c.style.height = height + 'px';
      }
    }
  }, { rootMargin: '300% 0px' });

  const marks = [];
  let settle;
  addEventListener('scroll', () => {
    clearTimeout(settle);
    settle = setTimeout(() => {
      let at = marks[0];
      for (const m of marks) if (m.getBoundingClientRect().top <= 1) at = m;
      if (at && location.pathname + location.search !== at.dataset.url) {
        history.replaceState(history.state, '', at.dataset.url);
      }
    }, 150);
  }, { passive: true });

  const add = (tiles, url) => tiles.forEach((t, i) => {
    cam.observe(t);
    if (!i) {
      t.dataset.url = url;
      marks.push(t);
    }
  });
  add([...grid.children], location.pathname + location.search);

  let pager = document.querySelector('nav.pager');
  let busy = false;
  const more = new IntersectionObserver(async es => {
    if (busy || !es.some(e => e.isIntersecting)) return;
    const next = pager && pager.querySelector('a[rel=next]');
    if (!next) return more.disconnect();
    busy = true;
    try {
      const r = await fetch(next.href);
      if (!r.ok) return;
      const doc = new DOMParser().parseFromString(await r.text(), 'text/html');
      const got = doc.querySelector('.covers');
      if (!got) return;
      const tiles = [...got.children];
      grid.append(...tiles);
      const u = new URL(next.href);
      add(tiles, u.pathname + u.search);
      const np = doc.querySelector('nav.pager');
      more.disconnect();
      if (!np) {
        pager.remove();
        pager = null;
        return;
      }
      pager.replaceWith(np);
      pager = np;
      more.observe(pager);
    } finally {
      busy = false;
    }
  }, { rootMargin: '200% 0px' });
  if (pager) more.observe(pager);
}

// The sort menu closes on Escape and on a click elsewhere.
for (const d of document.querySelectorAll('details.drop')) {
  document.addEventListener('click', e => {
    if (d.open && !d.contains(e.target)) d.open = false;
  });
  d.addEventListener('keydown', e => {
    if (e.key === 'Escape' && d.open) {
      d.open = false;
      d.querySelector('summary').focus();
    }
  });
}

// R reads on, from the banner, anywhere but a field.
document.addEventListener('keydown', e => {
  if (e.key !== 'r' && e.key !== 'R') return;
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  const t = e.target;
  if (t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
  const on = document.querySelector('a[data-read-on]');
  if (on) {
    e.preventDefault();
    location.href = on.href;
  }
});
