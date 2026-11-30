// The series page's script (src/ui/series.rs): a module, so it runs after
// the page is parsed. Without it the page works the same, by links and
// forms; with it:
//
// - select mode counts what is picked and its size in the bar, and keeps
//   the bar's buttons off while nothing is; Select all and Select unread
//   pick in place instead of loading the page again; shift and a click
//   picks a run;
// - the ⋯ menu closes on Escape and on a click elsewhere;
// - R reads on, anywhere but a field.

const form = document.querySelector('form[data-select]');
if (form) {
  const boxes = [...form.querySelectorAll('input[name=b]')];
  const n = form.querySelector('[data-n]');
  const size = form.querySelector('.actions [data-size]');
  const buttons = [...form.querySelectorAll('.actions button')];
  const word = n.textContent.replace(/^Pick (\S+).*$/, '$1');
  const one = word.replace(/s$/, '');
  const human = bytes => {
    const units = ['KB', 'MB', 'GB', 'TB'];
    let s = bytes / 1000;
    for (const u of units) {
      if (s < 999.5 || u === 'TB') return (s < 10 ? s.toFixed(1) : Math.round(s)) + ' ' + u;
      s /= 1000;
    }
  };
  const count = () => {
    const picked = boxes.filter(b => b.checked);
    if (picked.length) {
      n.textContent = picked.length + ' selected';
      size.textContent = ' · ' + human(picked.reduce((t, b) => t + Number(b.dataset.size), 0));
    } else {
      n.textContent = 'Pick ' + word + ', then';
      size.textContent = '';
    }
    for (const b of buttons) b.disabled = !picked.length;
    n.closest('[data-count]').setAttribute('aria-label', picked.length ? picked.length + ' ' + (picked.length === 1 ? one : word) + ' selected' : 'nothing selected');
  };
  form.addEventListener('change', count);
  // Shift and a click picks (or unpicks) every volume between two.
  let last = null;
  for (const b of boxes) {
    b.addEventListener('click', e => {
      if (e.shiftKey && last && last !== b) {
        const [from, to] = [boxes.indexOf(last), boxes.indexOf(b)].sort((x, y) => x - y);
        for (const x of boxes.slice(from, to + 1)) x.checked = b.checked;
        count();
      }
      last = b;
    });
  }
  for (const a of document.querySelectorAll('[data-pick]')) {
    a.addEventListener('click', e => {
      e.preventDefault();
      const unread = a.dataset.pick === 'unread';
      for (const b of boxes) b.checked = !unread || b.hasAttribute('data-unread');
      count();
    });
  }
  count();
}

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
