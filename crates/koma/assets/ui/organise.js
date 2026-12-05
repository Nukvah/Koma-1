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
    // Names offered as they are typed (a cosplay library's cosplayers).
    if (input.dataset.list) add.setAttribute('list', input.dataset.list);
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
    // A name picked from the offered ones is taken at once.
    add.addEventListener('input', (e) => {
      if (input.dataset.list && (!e.inputType || e.inputType === 'insertReplacementText')) take();
    });
    box.addEventListener('click', (e) => {
      if (e.target === box) add.focus();
    });
    paint();
  }

  // One book's cover: the pages in their own window; the page picked
  // there is a draft, saved with the details.
  const hero = changes.querySelector('.fl-cvhero');
  if (hero) {
    const win = hero.querySelector('.fl-cvwin');
    const radios = [...win.querySelectorAll('input[name=cover]')];
    const was = changes.elements.was_cover.value;
    const what = hero.dataset.what;
    const What = what[0].toUpperCase() + what.slice(1);
    const picked = () => radios.find((r) => r.checked) || radios[0];
    const pick = (n) => {
      const r = radios.find((x) => x.value === String(n));
      if (r) r.checked = true;
    };
    let opened = was;
    const show = () => {
      const r = picked();
      const n = r.value;
      const changed = n !== was;
      win.querySelector('[data-cover-n]').textContent = n;
      hero.querySelector('[data-cover-text]').textContent = `${What} ${n} of ${hero.dataset.of}`;
      hero.querySelector('[data-cover-tag]').hidden = !changed;
      hero.querySelector('[data-cover-first]').hidden = n === '1';
      const big = hero.querySelector('[data-cover-img]');
      const old = hero.querySelector('[data-cover-was]');
      if (changed) {
        const img = r.closest('label').querySelector('img');
        big.src = img.currentSrc || img.src;
        big.hidden = false;
        if (old) old.hidden = true;
        hero.querySelector('[data-cover-was-text]').textContent = was === '1' ? `Was the first ${what}.` : `Was ${what} ${was}.`;
      } else {
        big.hidden = true;
        big.removeAttribute('src');
        if (old) old.hidden = false;
      }
    };
    const open = () => {
      opened = picked().value;
      win.showModal();
      const r = picked();
      r.focus({ preventScroll: true });
      r.closest('label').scrollIntoView({ block: 'center' });
    };
    const close = (keep) => {
      if (!keep) pick(opened);
      win.close();
      show();
      changes.dispatchEvent(new Event('change'));
    };
    for (const b of hero.querySelectorAll('[data-cover-open]')) b.addEventListener('click', open);
    for (const b of win.querySelectorAll('[data-cover-cancel]')) b.addEventListener('click', () => close(false));
    win.querySelector('[data-cover-use]').addEventListener('click', () => close(true));
    win.querySelector('[data-cover-first-pick]').addEventListener('click', () => {
      pick(1);
      radios[0].focus();
      show();
    });
    hero.querySelector('[data-cover-first]').addEventListener('click', () => {
      pick(1);
      show();
      changes.dispatchEvent(new Event('change'));
    });
    // Esc closes as Cancel does.
    win.addEventListener('cancel', (e) => {
      e.preventDefault();
      close(false);
    });
    // A click outside the window, on its backdrop.
    win.addEventListener('click', (e) => {
      if (e.target === win) close(false);
    });
    win.addEventListener('change', show);
    // Enter on a page uses it, rather than sending the form; a double
    // click too.
    win.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && e.target.name === 'cover') {
        e.preventDefault();
        close(true);
      }
    });
    win.addEventListener('dblclick', (e) => {
      if (e.target.closest('.fl-pagegrid label')) close(true);
    });
    show();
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

// Convert pages: the books to convert, picked by bits per pixel; the
// count and size in the bar follow.
const picking = document.querySelector('.cv-books');
if (picking) {
  const boxes = [...picking.querySelectorAll('input[name=only]')];
  const count = document.querySelector('[data-picked-count] b');
  const button = document.querySelector('[data-convert-button]');
  const human = (bytes) => {
    let s = bytes / 1000;
    for (const u of ['KB', 'MB', 'GB', 'TB']) {
      if (s < 999.5 || u === 'TB') return (s < 10 ? s.toFixed(1) : Math.round(s)) + ' ' + u;
      s /= 1000;
    }
  };
  const books = (n) => n + (n === 1 ? ' book' : ' books');
  const sum = () => {
    const on = boxes.filter((b) => b.checked);
    count.textContent = books(on.length) + ' · ' + human(on.reduce((t, b) => t + +b.dataset.size, 0));
    button.textContent = 'Convert ' + books(on.length);
    button.disabled = !on.length;
  };
  picking.addEventListener('change', sum);
  for (const b of picking.querySelectorAll('[data-above]')) {
    b.addEventListener('click', () => {
      const above = +b.dataset.above;
      for (const x of boxes) x.checked = +x.dataset.bpp > above;
      sum();
    });
  }
}

// Convert pages' preview: the page at 1:1 (a pixel of it to a pixel of
// the screen) in a window. Left of the line, the page as it is; right of
// it, the part in view as the preset makes it, encoded by the worker each
// time the page is let go somewhere new. Dragged (or the arrow keys) to
// move around; the line dragged to compare.
const view = document.querySelector('.cv-view');
if (view) {
  const W = +view.dataset.w;
  const H = +view.dataset.h;
  const pages = [...view.querySelectorAll('.cv-page')];
  const now = view.querySelector('.cv-now');
  const part = view.querySelector('.cv-part');
  const made = document.querySelector('[data-made-text]');
  const MOST = 2048;
  let dpr = window.devicePixelRatio || 1;
  // The page's pixel at the window's top left: may be below 0 when the
  // page is smaller than the window (it is centred then).
  let px = 0;
  let py = 0;
  let split = 50;
  const room = () => [view.clientWidth * dpr, view.clientHeight * dpr];
  const clamp = () => {
    const [vw, vh] = room();
    px = W <= vw ? (W - vw) / 2 : Math.min(Math.max(px, 0), W - vw);
    py = H <= vh ? (H - vh) / 2 : Math.min(Math.max(py, 0), H - vh);
  };
  const place = () => {
    clamp();
    for (const p of pages) p.style.transform = `translate(${-px / dpr}px, ${-py / dpr}px)`;
  };
  const size = () => {
    dpr = window.devicePixelRatio || 1;
    now.style.width = W / dpr + 'px';
    now.style.height = H / dpr + 'px';
  };
  // The part in view, in the page's pixels.
  const inView = () => {
    const [vw, vh] = room();
    const x = Math.max(0, Math.floor(px));
    const y = Math.max(0, Math.floor(py));
    return {
      x, y,
      w: Math.min(W - x, Math.ceil(vw), MOST),
      h: Math.min(H - y, Math.ceil(vh), MOST),
    };
  };
  let asking = 0;
  let wait;
  const kb = (n) => (n < 1e6 ? Math.round(n / 1000) + ' KB' : (n / 1e6).toFixed(1) + ' MB');
  const ask = () => {
    clearTimeout(wait);
    const r = inView();
    const q = `pg=${view.dataset.pg}&preset=${view.dataset.preset}&x=${r.x}&y=${r.y}&w=${r.w}&ht=${r.h}`;
    const mine = ++asking;
    view.classList.add('busy');
    made.textContent = ' · encoding the part in view…';
    const look = () => fetch('/convert/preview?' + q, { cache: 'no-store' })
      .then((res) => (res.ok ? res.json() : Promise.reject(res.status)))
      .then((j) => {
        if (mine !== asking) return;
        if (!j.ready) { wait = setTimeout(look, 250); return; }
        if (!j.url) {
          view.classList.remove('busy');
          part.hidden = true;
          made.textContent = ' · stays as it is: the preset leaves this page';
          return;
        }
        const im = new Image();
        im.onload = () => {
          if (mine !== asking) return;
          part.src = im.src;
          Object.assign(part.style, {
            left: j.x / dpr + 'px', top: j.y / dpr + 'px',
            width: j.w / dpr + 'px', height: j.h / dpr + 'px',
          });
          part.hidden = false;
          view.classList.remove('busy');
          const less = j.page_bpp ? Math.round(100 * (1 - j.bpp / j.page_bpp)) : 0;
          made.textContent = ` · ${j.format.toUpperCase()} · this part ${j.bpp.toFixed(2)} bpp · ${kb(j.length)}`
            + (less > 0 ? ` · about −${less}% · ` : ' · ') + (j.ms < 1000 ? j.ms + ' ms' : (j.ms / 1000).toFixed(1) + ' s');
        };
        im.src = j.url;
      })
      .catch(() => { if (mine === asking) wait = setTimeout(look, 2000); });
    look();
  };
  // Dragging: near the line moves the line, elsewhere the page.
  let drag = null;
  view.addEventListener('pointerdown', (e) => {
    const box = view.getBoundingClientRect();
    const onLine = Math.abs(e.clientX - (box.left + (box.width * split) / 100)) < 18;
    drag = { line: onLine, x: e.clientX, y: e.clientY, px, py, moved: false };
    view.setPointerCapture(e.pointerId);
    if (!onLine) view.classList.add('grabbing');
  });
  view.addEventListener('pointermove', (e) => {
    if (!drag) return;
    if (drag.line) {
      const box = view.getBoundingClientRect();
      split = Math.min(100, Math.max(0, (100 * (e.clientX - box.left)) / box.width));
      view.style.setProperty('--x', split + '%');
      return;
    }
    px = drag.px - (e.clientX - drag.x) * dpr;
    py = drag.py - (e.clientY - drag.y) * dpr;
    drag.moved = true;
    place();
  });
  const drop = () => {
    if (drag && drag.moved) ask();
    drag = null;
    view.classList.remove('grabbing');
  };
  view.addEventListener('pointerup', drop);
  view.addEventListener('pointercancel', drop);
  let keyed;
  view.addEventListener('keydown', (e) => {
    const step = (e.shiftKey ? 400 : 100) * dpr;
    const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
    if (!by) return;
    e.preventDefault();
    px += by[0];
    py += by[1];
    place();
    clearTimeout(keyed);
    keyed = setTimeout(ask, 300);
  });
  let resized;
  window.addEventListener('resize', () => {
    clearTimeout(resized);
    resized = setTimeout(() => { size(); place(); ask(); }, 200);
  });
  // The middle of the page first.
  size();
  const [vw, vh] = room();
  px = (W - vw) / 2;
  py = (H - vh) / 2;
  place();
  ask();
}
// Pages that need more memory than there is: accepting it is asked only
// for Default, the preset that needs it.
const heavy = document.querySelector('[data-heavy]');
if (heavy) {
  const form = heavy.form;
  const look = () => { heavy.disabled = form.elements.preset.value !== 'default'; };
  form.addEventListener('change', look);
  look();
}
