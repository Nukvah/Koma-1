// Koma-1: the organise flows (src/ui/organise.rs). Every form works without
// this script; with it, Move's plan follows the choice as it is made, the
// naming plan counts what is ticked, and details marks the fields changed
// and shows lists as chips.

// ---- a form whose parts follow its fields (Move: where to, the plan)

const live = document.querySelector('form[data-live]');
if (live) {
  let timer = 0;
  let asked = null;
  const refresh = async () => {
    const q = new URLSearchParams(new FormData(live)).toString();
    const url = live.getAttribute('action') + '?' + q;
    asked?.abort();
    asked = new AbortController();
    let text;
    try {
      const r = await fetch(url, { signal: asked.signal, headers: { Accept: 'text/html' } });
      if (!r.ok) return;
      text = await r.text();
    } catch (_) {
      return;
    }
    const doc = new DOMParser().parseFromString(text, 'text/html');
    const focus = document.activeElement;
    const name = focus?.name;
    const at = focus?.selectionStart;
    for (const part of document.querySelectorAll('[data-live-part]')) {
      const fresh = doc.getElementById(part.id);
      if (fresh) part.replaceWith(fresh);
    }
    // The bar: its count and the main action.
    const bar = document.querySelector('.fl-bar');
    const freshBar = doc.querySelector('.fl-bar');
    if (bar && freshBar) bar.replaceWith(freshBar);
    const steps = document.querySelector('.fl-steps');
    const freshSteps = doc.querySelector('.fl-steps');
    if (steps && freshSteps) steps.replaceWith(freshSteps);
    // Typing in a field that was replaced carries on in the new one.
    if (name && !document.contains(focus)) {
      const again = live.querySelector(`[name="${CSS.escape(name)}"]:not([type="radio"])`);
      if (again) {
        again.focus();
        if (at != null && again.setSelectionRange) again.setSelectionRange(at, at);
      }
    }
    history.replaceState(null, '', url);
  };
  const soon = (ms) => {
    clearTimeout(timer);
    timer = setTimeout(refresh, ms);
  };
  live.addEventListener('change', (e) => {
    if (e.target.matches('[data-go]')) soon(0);
  });
  live.addEventListener('input', (e) => {
    const t = e.target;
    if (t.matches('[data-find]')) soon(220);
    if (t.matches('[data-pick]')) {
      const radio = live.querySelector(`input[type="radio"][value="${t.dataset.pick}"]`);
      if (radio) radio.checked = true;
      soon(300);
    }
    if (t.matches('input[name="name"], input[name="c"]:not(select), [data-live-text]')) soon(300);
  });
  live.addEventListener('submit', (e) => {
    e.preventDefault();
    soon(0);
  });
}

// A clash decided: skip the file, or keep both.
document.addEventListener('change', (e) => {
  const t = e.target;
  if (!t.matches('input[type="radio"][name^="clash"]')) return;
  const row = t.closest('.fl-clash');
  const skip = row.querySelector('[data-skip]');
  const book = skip.dataset.skip;
  let hidden = row.querySelector('input[type="hidden"][name="skip"]');
  if (skip.checked && !hidden) {
    hidden = document.createElement('input');
    hidden.type = 'hidden';
    hidden.name = 'skip';
    hidden.value = book;
    row.append(hidden);
  } else if (!skip.checked && hidden) {
    hidden.remove();
  }
});

// ---- ticks counted (the naming plan)

const ticks = document.querySelector('form[data-ticks]');
if (ticks) {
  const boxes = () => [...ticks.querySelectorAll('input[name="b"]')];
  const all = ticks.querySelector('[data-all]');
  const count = () => {
    const list = boxes();
    const on = list.filter((b) => b.checked).length;
    const label = document.querySelector('[data-ticked]');
    if (label) label.textContent = `${on} of ${list.length} renames ticked`;
    const go = document.querySelector('button[form="rename"]');
    if (go) {
      go.textContent = `Rename ${on} ${on === 1 ? 'file' : 'files'}`;
      go.disabled = on === 0;
    }
    if (all) {
      all.checked = on === list.length;
      all.indeterminate = on > 0 && on < list.length;
    }
  };
  ticks.addEventListener('change', (e) => {
    if (e.target === all) for (const b of boxes()) b.checked = all.checked;
    count();
  });
}

// ---- details: lists as chips, the fields changed marked and counted

const MIXED = '\u0001mixed';
const changes = document.querySelector('form[data-changes]');
if (changes) {
  const names = (v) => v.split(',').map((s) => s.trim()).filter(Boolean);
  // Tags for one sex are kept as female:robot and male:robot (typed so,
  // or as robot♀ / robot♂), and shown as robot♀️ and robot♂️.
  const SIGN = { female: '\u2640\uFE0F', male: '\u2642\uFE0F' };
  const sexed = (n) => {
    let m = /^(female|male):\s*(.+)$/i.exec(n);
    if (m) return [m[2], m[1].toLowerCase()];
    m = /^(.+?)\s*([\u2640\u2642])\uFE0F?$/.exec(n);
    if (m) return [m[1], m[2] === '\u2640' ? 'female' : 'male'];
    return [n, ''];
  };
  const kept = (n) => { const [t, s] = sexed(n); return s ? s + ':' + t : n; };
  const label = (n) => { const [t, s] = sexed(n); return s ? t + SIGN[s] : n; };
  for (const input of changes.querySelectorAll('input[data-chips]')) {
    const tags = input.name === 'tags';
    const show = tags ? label : (n) => n;
    const box = document.createElement('div');
    box.className = 'fl-chips';
    const add = document.createElement('input');
    add.className = 'fl-chip-add';
    add.placeholder = input.placeholder;
    add.setAttribute('aria-label', 'Add to ' + (input.closest('.field')?.querySelector('.fl-label')?.firstChild?.textContent || 'the list'));
    input.hidden = true;
    input.after(box);
    const paint = () => {
      box.textContent = '';
      for (const n of names(input.value)) {
        const chip = document.createElement('span');
        chip.className = 'chip';
        chip.textContent = show(n);
        const x = document.createElement('button');
        x.type = 'button';
        x.textContent = '✕';
        x.setAttribute('aria-label', 'Remove ' + show(n));
        x.addEventListener('click', () => {
          input.value = names(input.value).filter((m) => m !== n).join(', ');
          paint();
          input.dispatchEvent(new Event('input', { bubbles: true }));
          add.focus();
        });
        chip.append(x);
        box.append(chip);
      }
      box.append(add);
    };
    const take = () => {
      const more = names(add.value).map(tags ? kept : (n) => n);
      if (!more.length) return;
      const now = names(input.value);
      for (const m of more) if (!now.includes(m)) now.push(m);
      input.value = now.join(', ');
      add.value = '';
      paint();
      add.focus();
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    add.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ',') {
        e.preventDefault();
        take();
      } else if (e.key === 'Backspace' && !add.value) {
        const now = names(input.value);
        now.pop();
        input.value = now.join(', ');
        paint();
        add.focus();
        input.dispatchEvent(new Event('input', { bubbles: true }));
      }
    });
    add.addEventListener('blur', take);
    box.addEventListener('click', (e) => {
      if (e.target === box) add.focus();
    });
    paint();
  }

  const fields = [...changes.querySelectorAll('[data-field]')];
  const valueOf = (name) => {
    const el = changes.elements[name];
    return el ? el.value : '';
  };
  const mark = () => {
    const changed = [];
    for (const f of fields) {
      const name = f.dataset.field;
      const was = valueOf('was_' + name);
      const now = valueOf(name);
      const same = now === was || now === MIXED || (was === MIXED && now === '');
      const holder = f.closest('.field') || f;
      holder.classList.toggle('is-changed', !same);
      if (!same) changed.push(holder.querySelector('.fl-label')?.firstChild?.textContent || name);
    }
    const label = document.querySelector('[data-changed]');
    if (label) {
      label.textContent = changed.length
        ? `${changed.length} ${changed.length === 1 ? 'field' : 'fields'} changed · ${changed.join(', ')}`
        : 'Nothing changed yet';
    }
  };
  changes.addEventListener('input', mark);
  changes.addEventListener('change', mark);
  mark();
}

// Convert pages: the estimate is made by the worker from sample pages; the
// page is read again once they are done. The compare's slider moves the cut.
const estimating = document.querySelector('form[data-estimate]');
if (estimating) {
  const look = () => fetch(estimating.dataset.estimate, { cache: 'no-store' })
    .then(r => r.json())
    .then(j => { if (j.ready) location.reload(); else setTimeout(look, 1500); })
    .catch(() => setTimeout(look, 5000));
  setTimeout(look, 1500);
}
for (const slide of document.querySelectorAll('.cv-slide')) {
  const pair = slide.closest('.cv-pair');
  slide.addEventListener('input', () => pair.style.setProperty('--x', `${slide.value}%`));
}
