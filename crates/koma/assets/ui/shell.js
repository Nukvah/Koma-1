// The shell's script (src/ui/shell.rs): a module, so it runs after the page
// is parsed. Everything here also works without it, only slower.

// `/` and the search field open the quick search panel: assets/ui/search.js.

// Escape closes the phone's drawer.
document.addEventListener('keydown', e => {
  const nav = document.getElementById('nav');
  if (e.key === 'Escape' && nav && nav.checked) nav.checked = false;
});

// The theme picker: a choice shows at once and is saved in the background
// (the form posts and comes back without the script).
for (const form of document.querySelectorAll('form[data-themes]')) {
  const root = document.documentElement;
  const follow = form.querySelector('input[name=follow]');
  const save = () => {
    const body = new URLSearchParams({ theme: root.dataset.theme || 'afterglow' });
    if (follow && follow.checked) body.set('follow', '1');
    fetch('/theme', { method: 'POST', body, headers: { 'X-Koma-Fetch': '1' } }).catch(() => {});
  };
  form.addEventListener('click', e => {
    const tile = e.target instanceof Element && e.target.closest('button[name=theme]');
    if (!tile) return;
    e.preventDefault();
    root.dataset.theme = tile.value;
    for (const t of form.querySelectorAll('button[name=theme]')) t.setAttribute('aria-pressed', String(t === tile));
    save();
  });
  if (follow) follow.addEventListener('change', () => {
    root.toggleAttribute('data-follow', follow.checked);
    save();
  });
}

// Names cut with "…" (parts::fit): each is marked `.cut` with how far it is
// over, and the style slides it there and back (assets/ui/components.css).
{
  const measure = el => {
    const inner = el.firstElementChild;
    if (!inner) return;
    const over = Math.ceil(inner.getBoundingClientRect().width - el.clientWidth);
    const cut = over > 1;
    el.classList.toggle('cut', cut);
    if (cut) {
      el.style.setProperty('--fit-d', `${-(over + 6)}px`);
      el.style.setProperty('--fit-t', `${Math.min(24, 5 + over / 25).toFixed(1)}s`);
    }
  };
  const sizes = new ResizeObserver(seen => { for (const s of seen) measure(s.target); });
  const watch = root => {
    for (const el of root.querySelectorAll('.fit')) sizes.observe(el);
  };
  watch(document);
  new MutationObserver(changes => {
    for (const c of changes) for (const n of c.addedNodes) {
      if (!(n instanceof Element)) continue;
      if (n.classList.contains('fit')) sizes.observe(n);
      watch(n);
    }
  }).observe(document.body, { childList: true, subtree: true });
  document.fonts.ready.then(() => { for (const el of document.querySelectorAll('.fit')) measure(el); });
}
