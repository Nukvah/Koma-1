// The shell's script (src/ui/shell.rs): a module, so it runs after the page
// is parsed. Everything here also works without it, only slower.

// `/` goes to the search field from anywhere but a field.
document.addEventListener('keydown', e => {
  if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey) return;
  const t = e.target;
  if (t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
  const q = document.getElementById('q');
  if (q && q.offsetParent !== null) {
    e.preventDefault();
    q.focus();
    q.select();
  } else {
    location.href = '/search';
  }
});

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
