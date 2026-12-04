// The library's script (src/ui/library.rs): a module, so it runs after the
// page is parsed. The grid scrolls on without end; without this script its
// chunks are pages with a link to the next, which is what this follows.
//
// - Three screens before the end, the next chunk (the pager's next link) is
//   fetched and its covers appended, the pager swapped for the new one; a
//   chunk that fails is asked for again. Its covers are not lazy: they load
//   as soon as it is in, well before they are in view.
// - Cards stay as they are once in: the browser itself drops the pictures
//   it no longer shows, where a card taken out and put back would be laid
//   out, painted and decoded again, showing only its colour meanwhile.
// - The URL follows the chunk at the top of the view once scrolling stops,
//   so reload and back come back there.

const grid = document.querySelector('.covers[data-scroll]');
if (grid && 'IntersectionObserver' in window) {
  // The first card of each chunk, with its URL.
  const marks = [];
  const mark = (first, url) => {
    if (!first) return;
    first.dataset.url = url;
    marks.push(first);
  };
  mark(grid.firstElementChild, location.pathname + location.search);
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

  let pager = document.querySelector('nav.pager');
  let busy = false;
  // Watching the pager afresh makes the observer say at once whether it is
  // still near: after a chunk, the next follows while the end is close.
  const watch = () => {
    more.disconnect();
    if (pager) more.observe(pager);
  };
  const load = async () => {
    const next = pager && pager.querySelector('a[rel=next]');
    if (!next) return more.disconnect();
    busy = true;
    try {
      const r = await fetch(next.href);
      if (!r.ok) throw new Error(String(r.status));
      const doc = new DOMParser().parseFromString(await r.text(), 'text/html');
      const got = doc.querySelector('.covers');
      if (!got) throw new Error('no covers');
      const tiles = [...got.children];
      grid.append(...tiles);
      const u = new URL(next.href);
      mark(tiles[0], u.pathname + u.search);
      const np = doc.querySelector('nav.pager');
      if (np) {
        pager.replaceWith(np);
        pager = np;
      } else {
        pager.remove();
        pager = null;
      }
      busy = false;
      watch();
    } catch {
      // Asked again in a while: the server busy, or the network gone.
      busy = false;
      setTimeout(watch, 3000);
    }
  };
  const more = new IntersectionObserver(es => {
    if (!busy && es.some(e => e.isIntersecting)) load();
  }, { rootMargin: '300% 0px' });
  watch();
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

// Organise mode: what is picked counted in the bar, its buttons off while
// nothing is (Rename only for one thing); Select all and none in place;
// shift and a click picks a run; e opens it from the library.
const many = document.querySelector('form[data-many]');
if (many) {
  const boxes = () => [...many.querySelectorAll('input[type=checkbox]')];
  const n = many.querySelector('[data-n]');
  const sum = many.querySelector('[data-sum]');
  const first = n.textContent;
  const buttons = [...many.querySelectorAll('.actions button')];
  const [c1, cn, s1, sn, b1, bn] = many.dataset.many.split('|');
  const say = (k, one, more) => k + ' ' + (k === 1 ? one : more);
  const count = () => {
    const picked = boxes().filter(b => b.checked);
    const groups = picked.filter(b => b.name === 'c');
    const series = picked.filter(b => b.name === 's');
    const parts = [];
    if (groups.length) parts.push(say(groups.length, c1, cn));
    if (series.length) parts.push(say(series.length, s1, sn));
    n.textContent = picked.length ? parts.join(' and ') : first;
    const inAll = series.length + groups.reduce((t, b) => t + Number(b.dataset.series || 0), 0);
    const books = picked.reduce((t, b) => t + Number(b.dataset.books || 0), 0);
    sum.textContent = picked.length ? ` · ${say(inAll, s1, sn)} · ${say(books, b1, bn)}` : '';
    for (const b of buttons) b.disabled = !picked.length || (b.hasAttribute('data-one') && picked.length !== 1);
  };
  many.addEventListener('change', count);
  let last = null;
  many.addEventListener('click', e => {
    const b = e.target;
    if (!(b instanceof HTMLInputElement) || b.type !== 'checkbox') return;
    const list = boxes();
    if (e.shiftKey && last && last !== b) {
      const [from, to] = [list.indexOf(last), list.indexOf(b)].sort((x, y) => x - y);
      for (const x of list.slice(from, to + 1)) x.checked = b.checked;
      count();
    }
    last = b;
  });
  for (const a of document.querySelectorAll('.select-head [data-pick]')) {
    a.addEventListener('click', e => {
      e.preventDefault();
      for (const b of boxes()) b.checked = a.dataset.pick === 'all';
      count();
    });
  }
  count();
}

document.addEventListener('keydown', e => {
  if (e.key !== 'e' || e.ctrlKey || e.metaKey || e.altKey) return;
  const t = e.target;
  if (t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
  const go = document.querySelector('a[data-organise]');
  if (go) {
    e.preventDefault();
    location.href = go.href;
  }
});
