// The end of a volume's script (src/ui/reader.rs): its keys. Forward (the
// arrow of the book's direction, space, Enter) starts the next volume, or
// goes back to the series after the last; back goes to the volume's last
// page again; Escape to the series.

const { dir, up, back, forward } = document.body.dataset;
addEventListener('keydown', e => {
  if (e.altKey || e.ctrlKey || e.metaKey) return;
  const k = e.key;
  const t = e.target;
  // Enter and space on a link or button do what it does.
  if ((k === 'Enter' || k === ' ') && t instanceof HTMLElement && t.closest('a, button')) return;
  const ahead = dir === 'rtl' ? 'ArrowLeft' : 'ArrowRight';
  const behind = dir === 'rtl' ? 'ArrowRight' : 'ArrowLeft';
  let to = null;
  if (k === ahead || k === ' ' || k === 'Enter' || k === 'PageDown') to = forward;
  else if (k === behind || k === 'PageUp') to = back;
  else if (k === 'Escape') to = up;
  if (!to) return;
  e.preventDefault();
  location.href = to;
});
