// The settings pages' script (src/ui/settings.rs, src/ui/admin.rs): a
// module, so it runs after the page is parsed. Every form works without it.

// Copy: a sign-in link to give to someone.
for (const b of document.querySelectorAll('button[data-copy]')) {
  if (!navigator.clipboard) continue;
  b.hidden = false;
  b.addEventListener('click', () => {
    navigator.clipboard.writeText(b.dataset.copy).then(() => {
      b.lastChild.textContent = 'Copied';
      setTimeout(() => { b.lastChild.textContent = 'Copy'; }, 2e3);
    }, () => {});
  });
}

// A form whose choices are saved as they are made (Reading): no Save.
for (const f of document.querySelectorAll('form[data-auto]')) {
  const save = f.querySelector('.st-save');
  if (save) save.hidden = true;
  f.addEventListener('change', () => f.requestSubmit());
}

// The converter's night window is in the browser's time: its offset.
for (const tz of document.querySelectorAll('input[data-tz]')) tz.value = new Date().getTimezoneOffset();

// Jobs, live: one event stream; a job's bar and count move in place, and
// the page is read again when a job starts, stops or finishes.
const jobs = document.querySelector('[data-jobs]');
if (jobs && window.EventSource) {
  const live = document.querySelector('[data-live]');
  const events = new EventSource('/jobs/events');
  let again;
  const reload = () => { clearTimeout(again); again = setTimeout(() => location.reload(), 300); };
  events.onopen = () => { if (live) live.hidden = false; };
  events.onerror = () => { if (live) live.hidden = true; };
  events.onmessage = e => {
    let j;
    try { j = JSON.parse(e.data); } catch { return; }
    const el = jobs.querySelector(`[data-op="${j.id}"]`);
    if (!el || el.dataset.state !== j.state || !['running', 'paused'].includes(j.state)) return reload();
    const pct = j.total > 0 ? Math.floor(j.done * 100 / j.total) : 0;
    const bar = el.querySelector('.bar');
    if (bar) {
      bar.style.setProperty('--p', pct);
      bar.setAttribute('aria-valuenow', pct);
    }
    const text = el.querySelector('[data-text]');
    if (text && 'pages' in text.dataset) text.textContent = `${j.done} of ${j.total} pages · ${j.message}`;
    else if (text && j.total > 0) text.textContent = `${j.done} of ${j.total}`;
  };
  addEventListener('pagehide', () => events.close());
}

// Restoring a takeout (the admin's, on the takeout page): its ZIP parts,
// as they were downloaded, sent in pieces as the add page sends a file
// (each picks up again where the server got to after a dropped
// connection), then one change for the worker, followed on Jobs.
const restore = document.querySelector('[data-restore]');
if (restore) {
  const input = restore.querySelector('input[type=file]');
  const pick = restore.querySelector('[data-restore-pick]');
  const list = restore.querySelector('[data-restore-list]');
  const go = restore.querySelector('[data-restore-go]');
  const note = restore.querySelector('[data-restore-note]');
  const PIECE = 8 << 20;
  const MAX_PIECE = 64 << 20;
  const size = (n) =>
    n < 1 << 20 ? Math.max(1, Math.round(n / 1024)) + ' KB' : n < 1 << 30 ? Math.round(n / 1048576) + ' MB' : (n / 1073741824).toFixed(1) + ' GB';
  const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
  const api = async (method, url, body) => {
    const r = await fetch(url, { method, body, headers: typeof body === 'string' ? { 'Content-Type': 'application/json' } : {} });
    let j = {};
    try {
      j = await r.json();
    } catch (_) {
      /* no body */
    }
    return { ok: r.ok, status: r.status, j };
  };
  const say = (text, bad) => {
    note.textContent = text;
    note.className = bad ? 'note danger' : 'dim small';
    note.hidden = !text;
  };
  let picked = [];
  let rows = [];
  let sending = false;
  pick.hidden = false;
  pick.addEventListener('click', () => input.click());
  input.addEventListener('change', () => {
    if (sending) return;
    picked = [...input.files]
      .filter((f) => /\.zip$/i.test(f.name))
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
    input.value = '';
    list.textContent = '';
    rows = picked.map((f) => {
      const state = document.createElement('span');
      state.className = 'dim';
      state.textContent = size(f.size) + ' · waiting';
      const pc = document.createElement('span');
      pc.className = 'st-size dim small';
      const b = document.createElement('b');
      b.textContent = f.name;
      const grow = document.createElement('span');
      grow.className = 'grow';
      grow.append(b, state);
      const row = document.createElement('div');
      row.className = 'st-row';
      row.append(grow, pc);
      list.append(row);
      return { state, pc };
    });
    const total = picked.reduce((s, f) => s + f.size, 0);
    go.hidden = !picked.length;
    go.textContent = 'Restore from ' + picked.length + (picked.length === 1 ? ' part' : ' parts') + ' (' + size(total) + ')';
    say(picked.length ? '' : 'Pick the takeout’s ZIP files.', !picked.length);
  });
  // A request tried again while the network fails, longer each time.
  const retry = async (what, row) => {
    for (let t = 0; ; t++) {
      try {
        const r = await what();
        if (r.status < 500 && (r.status !== 409 || r.j.received !== undefined)) return r;
      } catch (_) {
        /* the network: try again */
      }
      if (t >= 8) throw new Error('the connection kept dropping');
      row.state.textContent = 'The connection dropped; trying again in ' + (1 << Math.min(t, 5)) + ' s';
      await sleep(1000 << Math.min(t, 5));
    }
  };
  const send = async (f, row, batch) => {
    const r = await retry(() => api('POST', '/up', JSON.stringify({ restore: true, kind: 'file', name: f.name, size: f.size, batch })), row);
    if (!r.ok) throw new Error(r.j.error || 'refused');
    const id = r.j.id;
    let at = 0;
    let piece = PIECE;
    while (at < f.size) {
      const end = Math.min(at + piece, f.size);
      const t0 = Date.now();
      const p = await retry(() => api('PATCH', '/up/' + id + '?offset=' + at, f.slice(at, end)), row);
      if (p.j.received === undefined) throw new Error(p.j.error || 'refused');
      const took = Date.now() - t0;
      if (p.j.received === end && took < 2000) piece = Math.min(piece * 2, MAX_PIECE);
      else if (took > 10000) piece = Math.max(piece / 2, PIECE);
      at = p.j.received;
      row.state.textContent = 'Sending · ' + size(at) + ' of ' + size(f.size);
      row.pc.textContent = Math.floor((at * 100) / Math.max(f.size, 1)) + '%';
    }
    const d = await retry(() => api('POST', '/up/' + id + '/done'), row);
    if (!d.ok) throw new Error(d.j.error || 'refused');
    row.state.textContent = 'Sent';
    row.pc.textContent = '100%';
    return id;
  };
  const leave = (e) => e.preventDefault();
  go.addEventListener('click', async () => {
    if (sending || !picked.length) return;
    sending = true;
    go.disabled = true;
    pick.disabled = true;
    addEventListener('beforeunload', leave);
    say('Keep this page open until every part is sent.');
    const batch = Math.random().toString(36).slice(2, 12);
    const ids = [];
    try {
      for (let i = 0; i < picked.length; i++) ids.push(await send(picked[i], rows[i], batch));
      const r = await retry(() => api('POST', '/takeout/restore', JSON.stringify({ uploads: ids })), rows[rows.length - 1]);
      if (!r.ok) throw new Error(r.j.error || 'refused');
      removeEventListener('beforeunload', leave);
      location.href = '/jobs';
    } catch (e) {
      removeEventListener('beforeunload', leave);
      say('Not restored: ' + e.message + '. Pick the parts again to try once more.', true);
      sending = false;
      go.disabled = false;
      pick.disabled = false;
    }
  });
}
