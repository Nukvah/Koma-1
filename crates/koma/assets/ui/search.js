// Quick search (src/ui/search.rs; docs/UI/search/Quick.html): `/` from
// anywhere but a field opens the panel, results come as you type from
// `GET /search/quick`, ↑ ↓ move through them, ↵ opens one, `r` reads on
// in it, ⇧↵ shows every result. Without this script the shell's search
// field is a form to the results page.

const dlg = document.getElementById('qs');
const field = dlg && dlg.querySelector('input[name=q]');
const pick = dlg && dlg.querySelector('select[name=l]');
const body = document.getElementById('qs-body');
const own = document.querySelector('.top.searching input[name=q]');

const typing = t => t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));

// What was fetched, by URL, for this page's life: typing back to a query
// shows it at once.
const cache = new Map();
let pending = null;

const quickUrl = () => {
  const p = new URLSearchParams({ q: field.value });
  if (pick && pick.value) p.set('l', pick.value);
  return '/search/quick?' + p;
};
const allUrl = () => {
  const p = new URLSearchParams({ q: field.value });
  if (pick && pick.value) p.set('l', pick.value);
  return '/search?' + p;
};

const items = () => [...body.querySelectorAll('.qs-item')];
let at = 0;
const select = (i, focus) => {
  const list = items();
  if (!list.length) { at = 0; return; }
  at = Math.max(0, Math.min(i, list.length - 1));
  list.forEach((el, n) => el.setAttribute('aria-selected', String(n === at)));
  const el = list[at];
  if (focus) el.focus();
  el.scrollIntoView({ block: 'nearest' });
};

const show = html => {
  body.innerHTML = html;
  select(0, false);
};

async function update() {
  const url = quickUrl();
  const known = cache.get(url);
  if (known !== undefined) { show(known); return; }
  if (pending) pending.abort();
  const ctl = new AbortController();
  pending = ctl;
  try {
    const r = await fetch(url, { signal: ctl.signal });
    if (!r.ok) return;
    const html = await r.text();
    cache.set(url, html);
    if (url === quickUrl()) show(html);
  } catch (_) { /* aborted by the next keystroke, or offline */ }
}

// The search is kept as a recent one when a result is opened from it.
const remember = q => {
  q = (q || '').trim();
  if (!q) return;
  fetch('/search/recent', {
    method: 'POST', keepalive: true,
    body: new URLSearchParams({ q }), headers: { 'X-Koma-Fetch': '1' },
  }).catch(() => {});
};

function open(text) {
  if (!dlg) return;
  if (!dlg.open) dlg.showModal();
  if (typeof text === 'string') field.value = text;
  field.focus();
  field.select();
  update();
}

if (dlg) {
  // Each keystroke asks at once (the server answers in a few
  // milliseconds); the next one cancels a request still under way.
  field.addEventListener('input', update);
  if (pick) pick.addEventListener('change', () => { update(); field.focus(); });

  const go = (href, read) => {
    const el = items()[at];
    if (el && !el.dataset.q) remember(field.value);
    location.href = href || (read && el && el.dataset.read) || (el && el.href);
  };

  dlg.addEventListener('keydown', e => {
    // The page's own keys (R to read on in the library) wait while the
    // panel is open.
    e.stopPropagation();
    // A search field would only clear itself on the first Escape.
    if (e.key === 'Escape') { e.preventDefault(); dlg.close(); return; }
    const list = items();
    const inField = e.target === field;
    const onItem = e.target instanceof Element && e.target.classList.contains('qs-item');
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      if (!inField && !onItem) return;
      e.preventDefault();
      if (!list.length) return;
      const down = e.key === 'ArrowDown';
      if (inField) { if (down) select(list.length > 1 ? at + 1 : at, true); return; }
      if (!down && at === 0) { field.focus(); return; }
      select(at + (down ? 1 : -1), true);
    } else if (e.key === 'Enter' && (inField || onItem)) {
      e.preventDefault();
      if (e.shiftKey) { remember(field.value); location.href = allUrl(); return; }
      if (!list.length) { if (field.value.trim()) location.href = allUrl(); return; }
      go();
    } else if (e.key === 'r' && onItem && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      if (e.target.dataset.read) go(null, true);
    } else if (onItem && !e.ctrlKey && !e.metaKey && !e.altKey && (e.key.length === 1 || e.key === 'Backspace')) {
      // Typing on a result goes on in the field.
      field.focus();
    }
  });

  body.addEventListener('click', e => {
    const a = e.target instanceof Element && e.target.closest('a');
    if (!a) return;
    if (a.matches('.qs-item:not([data-q])')) remember(field.value);
    else if (a.matches('[data-all]')) remember(field.value);
  });
  body.addEventListener('pointermove', e => {
    const el = e.target instanceof Element && e.target.closest('.qs-item');
    if (el) { const i = items().indexOf(el); if (i !== at) select(i, false); }
  });
  // A click on the dimmed page outside the panel closes it.
  dlg.addEventListener('click', e => { if (e.target === dlg) dlg.close(); });
  dlg.querySelector('.qs-cancel').addEventListener('click', () => dlg.close());
  // The shell's field and the phone's search button open the panel.
  for (const el of document.querySelectorAll('[data-quick]')) {
    if (el.tagName === 'FORM') {
      const input = el.querySelector('input');
      input.addEventListener('focus', () => { const v = input.value; input.blur(); open(v); });
      el.addEventListener('submit', e => { e.preventDefault(); open(input.value); });
    } else {
      el.addEventListener('click', e => { e.preventDefault(); open(); });
    }
  }
}

// `/` from anywhere but a field: the results page's own field, else the
// panel.
document.addEventListener('keydown', e => {
  if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey || typing(e.target)) return;
  if (dlg && dlg.open) return;
  e.preventDefault();
  if (own) { own.focus(); own.select(); } else open();
});

// The results page: Cancel goes back where the search began.
const cancel = document.querySelector('[data-cancel]');
if (cancel) cancel.addEventListener('click', e => {
  if (history.length > 1 && document.referrer.startsWith(location.origin)) { e.preventDefault(); history.back(); }
});
