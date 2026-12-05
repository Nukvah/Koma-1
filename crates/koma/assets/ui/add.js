// Koma-1: adding files (docs/UI/add: Drop, Sending). A drop is read in the
// browser by name only, the server plans it, and the review shows where
// each item goes; nothing is sent before "Add". Another drop before "Add"
// joins the first. Files go in pieces (8 MB, growing to 64 MB on a fast
// connection) that pick up again after a dropped connection; folders of
// images are sent in runs of images, many in one request, and packed on the
// server. A few files go at once. Pause stops between pieces and carries on
// where it stopped (the server keeps an upload a day). Then the worker files
// the drop as one change, with Undo. In a cosplay library every archive
// lands as a ZIP.

const root = document.querySelector('[data-add]');
const review = document.querySelector('[data-review]');
if (root && review) {
  const ds = root.dataset;
  const CHUNK = 8 << 20;
  const MAX_CHUNK = 64 << 20;
  // Files sent at once, and the most a run of a pack's images holds.
  const AT_ONCE = 3;
  const RUN_BYTES = 16 << 20;
  const RUN_FILES = 128;
  const META = /(^|\/)(metadata\.json|comicinfo\.xml)$/i;
  let files = [];
  let items = [];
  let plan = null;
  let stop = false;
  let paused = false;
  let wake = null;

  const el = (tag, attrs, ...kids) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v == null || v === false) continue;
      if (k === 'class') e.className = v;
      else if (k === 'text') e.textContent = v;
      else if (k in e && typeof v !== 'string') e[k] = v;
      else e.setAttribute(k, v === true ? '' : v);
    }
    e.append(...kids.filter((k) => k != null && k !== false));
    return e;
  };
  // A name that may not fit, cut with "…" (as parts::fit on the server).
  const fit = (text) => el('span', { class: 'fit', title: text }, el('span', { text }));
  const size = (n) =>
    n < 1 << 20
      ? Math.max(1, Math.round(n / 1024)) + ' KB'
      : n < 1 << 30
        ? Math.round(n / 1048576) + ' MB'
        : (n / 1073741824).toFixed(1) + ' GB';
  const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
  const api = async (method, url, body) => {
    const r = await fetch(url, {
      method,
      body,
      headers: body && typeof body === 'string' ? { 'Content-Type': 'application/json' } : {},
    });
    let j = {};
    try {
      j = await r.json();
    } catch (_) {
      /* no body */
    }
    return { ok: r.ok, status: r.status, j };
  };
  const today = () => new Date().toISOString().slice(0, 10);
  const base = (p) => p.slice(p.lastIndexOf('/') + 1);
  const ext = (p) => (p.includes('.') ? p.slice(p.lastIndexOf('.') + 1).toUpperCase() : '');
  const std = el('input', { type: 'checkbox', role: 'switch', checked: true });
  // What a pack holds: '52 images · 1 video'.
  const VIDEO = /\.(mp4|m4v|mov|webm|mkv)$/i;
  const holds = (j) => {
    const v = j.pages.filter((i) => VIDEO.test(items[i].path)).length;
    const n = j.pages.length - v;
    return [n ? n + (n === 1 ? ' image' : ' images') : '', v ? v + (v === 1 ? ' video' : ' videos') : ''].filter(Boolean).join(' · ');
  };
  // The name a job lands with, as the server gives it (drops::landing_name).
  const ARCHIVE = /\.(cbz|zip|cb7|7z|cbr|rar)$/i;
  const cosplay = () => !!(plan && plan.cosplay);
  const asDropped = (name) => (cosplay() ? name.replace(ARCHIVE, '.zip') : name.replace(/\.(cb7|7z)$/i, '.cbz'));
  const landing = (j) => (std.checked && j.to) || asDropped(j.name);
  // What the server makes of a dropped archive on the way in.
  const becomes = (name) =>
    cosplay() ? (ARCHIVE.test(name) && !/\.zip$/i.test(name) ? 'ZIP' : '') : /\.(cb7|7z)$/i.test(name) ? 'CBZ' : '';
  const steps = (n) => {
    const nav = document.querySelector('.fl-steps');
    if (!nav) return;
    nav.querySelectorAll('.fl-step').forEach((s, i) => {
      s.classList.toggle('done', i < n);
      s.classList.toggle('now', i === n);
      if (i === n) s.setAttribute('aria-current', 'step');
      else s.removeAttribute('aria-current');
      const mark = s.querySelector('.n');
      if (i < n) mark.textContent = '✓';
      else mark.textContent = String(i + 1);
    });
  };
  const bar = (...kids) => {
    document.querySelector('.fl-bar')?.remove();
    if (!kids.length) return null;
    const b = el('div', { class: 'actions fl-bar', role: 'toolbar', 'aria-label': 'Actions' }, ...kids);
    document.querySelector('.flow').append(b);
    return b;
  };

  // ---- reading the drop

  // A file dropped twice (the same path, size and time) is taken once.
  let seen = new Set();
  const add = (f, path) => {
    const key = path + '\0' + f.size + '\0' + f.lastModified;
    if (seen.has(key)) return;
    seen.add(key);
    files.push(f);
    items.push({ path, size: f.size });
  };
  // What the browser could not read (a name it refuses, a path too long,
  // a file only in the cloud): left out and said, the rest goes on.
  let unread = [];
  const title = (text) => {
    root.querySelector('[data-drop-title]').textContent = text;
  };
  const counted = () => {
    if (items.length % 100 === 0) title('Reading the drop… ' + items.length + ' files');
  };
  const walk = async (entry, path) => {
    if (entry.isFile) {
      try {
        add(await new Promise((ok, no) => entry.file(ok, no)), path + entry.name);
        counted();
      } catch (_) {
        unread.push(path + entry.name);
      }
    } else if (entry.isDirectory) {
      const r = entry.createReader();
      for (;;) {
        let batch;
        try {
          batch = await new Promise((ok, no) => r.readEntries(ok, no));
        } catch (_) {
          unread.push(path + entry.name + '/');
          break;
        }
        if (!batch.length) break;
        // A folder's files are asked for at once, added in their order;
        // its folders one after another.
        const here = path + entry.name + '/';
        const got = await Promise.all(
          batch.map((e) => (e.isFile ? new Promise((ok, no) => e.file(ok, no)).catch(() => null) : null)),
        );
        batch.forEach((e, i) => {
          if (!e.isFile) return;
          if (got[i]) {
            add(got[i], here + e.name);
            counted();
          } else unread.push(here + e.name);
        });
        for (const e of batch) if (e.isDirectory) await walk(e, here);
      }
    }
  };
  // A note over the review: what went wrong, said once.
  const warn = (kind, text) => {
    review.querySelector('[data-note="' + kind + '"]')?.remove();
    const n = el('div', { class: 'note danger', role: 'alert', 'data-note': kind }, el('span', { class: 'grow', text }));
    review.prepend(n);
  };
  const unreadNote = () => {
    if (!unread.length) return;
    const some = unread.slice(0, 5).join(', ') + (unread.length > 5 ? '…' : '');
    warn('unread', 'The browser could not read ' + unread.length + (unread.length === 1 ? ' file or folder' : ' files or folders') + ', left out: ' + some);
  };
  // Rows unticked in the review, by what was dropped: kept when a new drop
  // joins the list.
  let off = new Set();
  const start = () => {
    files = [];
    items = [];
    unread = [];
    seen = new Set();
    off = new Set();
    plan = null;
    review.textContent = '';
    bar();
    steps(0);
    root.querySelector('[data-drop-title]').textContent = 'Drop files or folders here';
  };
  // The whole page takes a drop.
  document.addEventListener('dragover', (e) => {
    e.preventDefault();
    root.classList.add('over');
  });
  document.addEventListener('dragleave', (e) => {
    if (!e.relatedTarget) root.classList.remove('over');
  });
  document.addEventListener('drop', async (e) => {
    e.preventDefault();
    root.classList.remove('over');
    if (sending) return;
    if (!items.length) start();
    const entries = [...e.dataTransfer.items]
      .map((i) => i.webkitGetAsEntry && i.webkitGetAsEntry())
      .filter(Boolean);
    title('Reading the drop…');
    if (entries.length) for (const en of entries) await walk(en, '');
    else for (const f of e.dataTransfer.files) add(f, f.name);
    ask();
  });
  for (const input of root.querySelectorAll('input[type=file]')) {
    input.addEventListener('change', () => {
      if (sending) return;
      if (!items.length) start();
      for (const f of input.files) add(f, f.webkitRelativePath || f.name);
      input.value = '';
      ask();
    });
  }

  // ---- the review

  // Each drop asks again for the whole list; only the latest answer shows.
  let asked = 0;
  async function ask() {
    if (!items.length) {
      title('Drop files or folders here');
      unreadNote();
      return;
    }
    const mine = ++asked;
    title('Planning ' + items.length + (items.length === 1 ? ' file…' : ' files…'));
    const meta = {};
    for (let i = 0; i < items.length; i++) {
      if (META.test(items[i].path) && files[i].size < 1 << 20) meta[i] = await files[i].text().catch(() => '');
    }
    const body = { library: ds.library, items, meta, today: today() };
    if (ds.series) body.series = +ds.series;
    if (ds.collection) body.collection = ds.collection;
    let r;
    try {
      r = await api('POST', '/up/plan', JSON.stringify(body));
    } catch (e) {
      r = { ok: false, status: e.message, j: {} };
    }
    if (mine !== asked || sending) return;
    if (!r.ok) {
      title('Drop files or folders here');
      warn('plan', 'The drop could not be planned: ' + (r.j.error || r.status));
      unreadNote();
      return;
    }
    plan = r.j;
    show();
    unreadNote();
  }

  const where = (j) => {
    let parts = (j.path || '').split('/').filter(Boolean);
    const lib = ds.library.split('/').filter(Boolean);
    if (lib.length && lib.every((x, i) => parts[i] === x)) parts = [ds.libraryName, ...parts.slice(lib.length)];
    return parts.length ? parts.join(' / ') + ' /' : ds.to + ' /';
  };

  let painters = [];
  std.addEventListener('change', () => painters.forEach((p) => p()));
  function show() {
    painters = [];
    steps(1);
    root.querySelector('[data-drop-title]').textContent = 'Drop more files or folders here';
    review.textContent = '';
    const jobs = plan.jobs;
    const fresh = [...new Set(jobs.filter((j) => j.new).map((j) => j.path))];
    const into = new Map();
    for (const j of jobs.filter((j) => !j.new)) into.set(j.path, (into.get(j.path) || 0) + 1);
    const sum = el('div', { class: 'fl-review-sum' });
    if (fresh.length) {
      const names = fresh.map((p) => base(p) || ds.to);
      sum.append(el('span', { class: 'pill' }, el('b', { text: fresh.length + ' new series' }), fit('· ' + names.slice(0, 3).join(', ') + (names.length > 3 ? '…' : ''))));
    }
    for (const [p, n] of into) sum.append(el('span', { class: 'pill' }, el('b', { text: String(n) }), fit('into ' + (base(p) || ds.to))));
    if (plan.refused.length) sum.append(el('span', { class: 'pill warn' }, el('b', { text: String(plan.refused.length) }), ' not taken'));
    if (plan.ignored.length) sum.append(el('span', { class: 'pill' }, el('b', { text: String(plan.ignored.length) }), ' left out (system or text files)'));

    const list = el('div', { class: 'fl-dropslist' });
    for (const j of jobs) {
      const pack = j.kind === 'pack';
      const first = pack ? items[j.pages[0]].path : items[j.file].path;
      const dropped = pack ? first.slice(0, first.lastIndexOf('/') + 1) || 'Loose images' : first;
      const what = pack ? 'Folder · ' + holds(j) : ext(first) + ' · ' + size(j.size);
      const name = el('code', { class: 'fl-path' });
      const paint = () => {
        name.textContent = landing(j);
      };
      paint();
      painters.push(paint);
      const converts = !pack && becomes(first);
      const badge = pack
        ? el('span', { class: 'fl-badge info', text: 'Packed from ' + holds(j) })
        : converts
          ? el('span', { class: 'fl-badge info', text: 'Becomes ' + converts })
          : el('span', { class: 'fl-badge ok', text: 'Ready' });
      const key = pack ? 'p:' + first : 'f:' + first;
      j.on = el('input', { type: 'checkbox', checked: !off.has(key), 'aria-label': 'Add ' + dropped });
      j.row = el(
        'div',
        { class: 'fl-dropped' },
        j.on,
        el('span', {}, el('code', { class: 'fl-path', text: dropped }), el('span', { class: 'dim', text: what })),
        el(
          'span',
          {},
          el('span', { class: 'dim', text: where(j) + (j.new ? ' · new series' : '') }),
          name,
          j.note ? el('span', { class: 'dim', text: 'Keeps its name: ' + j.note }) : null,
        ),
        badge,
      );
      j.row.classList.toggle('off', !j.on.checked);
      j.on.addEventListener('change', () => {
        j.row.classList.toggle('off', !j.on.checked);
        if (j.on.checked) off.delete(key);
        else off.add(key);
      });
      list.append(j.row);
    }
    for (const r of plan.refused) {
      const p = items[r.file].path;
      list.append(
        el(
          'div',
          { class: 'fl-dropped off' },
          el('input', { type: 'checkbox', disabled: true, 'aria-label': 'Add ' + p }),
          el('span', {}, el('code', { class: 'fl-path', text: p }), el('span', { class: 'dim', text: ext(p) + ' · ' + size(items[r.file].size) })),
          el('span', {}, el('span', { class: 'dim', text: r.why }), el('code', { class: 'fl-path', text: 'Not sent' })),
          el('span', { class: 'fl-badge warn', text: 'Not taken' }),
        ),
      );
    }
    review.append(
      el(
        'section',
        { class: 'fl-card', 'aria-label': 'Review' },
        el('div', { class: 'fl-plan-head' }, el('h2', { text: 'What this drop becomes' }), el('label', { class: 'switch' }, std, 'Names to the standard')),
        sum,
        jobs.length || plan.refused.length
          ? el('div', { class: 'fl-drops-cols', 'aria-hidden': 'true' }, el('span'), el('span', { text: 'Dropped' }), el('span', { text: 'Goes to' }), el('span', { text: 'Becomes' }))
          : el('p', { class: 'dim', text: 'Nothing in this drop can be added.' }),
        list,
        el('p', { class: 'small dim', text: 'A file already in the library, byte for byte, is found by the worker and not added twice.' }),
      ),
    );
    const count = el('b');
    const line = el('span', { class: 'dim' });
    const go = el('button', { class: 'btn primary', type: 'button' });
    const paintCount = () => {
      const on = jobs.filter((j) => j.on.checked);
      count.textContent = on.length + ' to add';
      line.textContent = ' · ' + size(on.reduce((s, j) => s + j.size, 0)) + ' to send · to ' + ds.to;
      go.textContent = 'Add ' + on.length;
      go.disabled = !on.length;
    };
    for (const j of jobs) j.on.addEventListener('change', paintCount);
    paintCount();
    go.addEventListener('click', send);
    const clear = el('button', { class: 'btn', type: 'button', text: 'Clear the drop' });
    clear.addEventListener('click', start);
    bar(el('span', { class: 'grow' }, count, line), clear, go);
  }

  // ---- sending

  const waitWhilePaused = async () => {
    while (paused && !stop) await new Promise((ok) => (wake = ok));
  };

  async function retry(what, row) {
    for (let t = 0; ; t++) {
      if (stop) throw new Error('cancelled');
      await waitWhilePaused();
      try {
        const r = await what();
        if (r.status < 500 && r.status !== 409) return r;
        if (r.status === 409 && r.j.received !== undefined) return r;
        if (r.status === 409 && r.j.error === 'already in this pack') return r;
      } catch (_) {
        /* the network: try again */
      }
      if (t >= 8) throw new Error('the connection kept dropping');
      row.dropped = true;
      row.warn.textContent = 'The connection dropped; trying again in ' + (1 << Math.min(t, 5)) + ' s';
      await sleep(1000 << Math.min(t, 5));
    }
  }

  let sent = 0;
  let total = 0;
  let sending = false;
  let began = 0;
  let pausedFor = 0;
  let pausedAt = 0;
  const ring = el('div', { class: 'fl-ring', role: 'img', 'aria-label': '0 percent sent' }, el('span', { text: '0%' }));
  const headline = el('b');
  const detail = el('span', { class: 'dim' });
  const overall = () => {
    const pc = Math.floor((sent * 100) / Math.max(total, 1));
    ring.style.setProperty('--p', pc);
    ring.firstChild.textContent = pc + '%';
    ring.setAttribute('aria-label', pc + ' percent sent');
    const spent = (Date.now() - began - pausedFor) / 1000;
    const rate = spent > 2 ? sent / spent : 0;
    const left = rate > 0 ? (total - sent) / rate : 0;
    const when = paused
      ? 'paused'
      : rate > 0
        ? left < 60
          ? 'under a minute left'
          : 'about ' + Math.round(left / 60) + ' min left'
        : 'starting';
    const speed = rate > 0 && !paused ? ' · ' + size(rate) + '/s' : '';
    detail.textContent = size(sent) + ' of ' + size(total) + speed + ' · ' + when + ' · in pieces that pick up again after a dropped connection';
  };
  const rowFor = (j) => {
    const r = {
      state: el('span', { class: 'dim', text: 'Waiting' + (j.kind !== 'pack' && becomes(j.name) ? ' · becomes ' + becomes(j.name) + ' on the server' : '') }),
      meter: el('span', { class: 'bar', style: '--p:0' }),
      pc: el('span', { class: 'pc', text: '0%' }),
      warn: el('span', { class: 'warnline' }),
      dropped: false,
    };
    r.el = el('div', { class: 'fl-file' }, el('span', {}, el('code', { class: 'fl-path', text: landing(j) }), r.warn), el('span', {}, r.state, r.meter), r.pc);
    r.set = (done, of, text) => {
      const pc = Math.floor((done * 100) / Math.max(of, 1));
      r.meter.style.setProperty('--p', pc);
      r.pc.textContent = pc + '%';
      if (text) r.state.textContent = text;
    };
    return r;
  };

  async function sendFile(j, row) {
    const f = files[j.file];
    const r = await retry(() => api('POST', '/up', JSON.stringify({ library: plan.library, kind: 'file', name: j.name, size: f.size, batch })), row);
    if (!r.ok) throw new Error(r.j.error || 'refused');
    const id = r.j.id;
    let at = 0;
    let piece = CHUNK;
    while (at < f.size) {
      await waitWhilePaused();
      if (stop) throw new Error('cancelled');
      const end = Math.min(at + piece, f.size);
      const t0 = Date.now();
      const p = await retry(() => api('PATCH', '/up/' + id + '?offset=' + at, f.slice(at, end)), row);
      // A piece that went quickly: a bigger one next (fewer round trips);
      // a slow one: smaller (a dropped connection costs less).
      const took = Date.now() - t0;
      if (p.j.received === end && took < 2000) piece = Math.min(piece * 2, MAX_CHUNK);
      else if (took > 10000) piece = Math.max(piece / 2, CHUNK);
      if (p.j.received === undefined) throw new Error(p.j.error || 'refused');
      if (row.dropped) {
        row.warn.textContent = 'The connection dropped; carried on from ' + size(p.j.received);
        row.dropped = false;
      }
      sent += p.j.received - at;
      at = p.j.received;
      row.set(at, f.size, 'Sending · ' + size(at) + ' of ' + size(f.size));
      overall();
    }
    return id;
  }

  async function sendPack(j, row) {
    const r = await retry(() => api('POST', '/up', JSON.stringify({ library: plan.library, kind: 'pack', name: j.name, batch })), row);
    if (!r.ok) throw new Error(r.j.error || 'refused');
    const id = r.j.id;
    const all = [...j.pages, ...j.extras];
    let k = 0;
    for (let x = 0; x < all.length; ) {
      await waitWhilePaused();
      if (stop) throw new Error('cancelled');
      const f = files[all[x]];
      const name = base(items[all[x]].path);
      const to = '/up/' + id + '/m?name=' + encodeURIComponent(name);
      if (f.size <= CHUNK) {
        // A run of small ones, back to back in one request: the server
        // reads past any it has already, so a run can be sent again whole.
        const run = [];
        let bytes = 0;
        while (x < all.length && run.length < RUN_FILES) {
          const g = files[all[x]];
          if (g.size > CHUNK || (run.length && bytes + g.size > RUN_BYTES)) break;
          run.push(all[x]);
          bytes += g.size;
          x++;
        }
        const q = run.map((i) => 'name=' + encodeURIComponent(base(items[i].path)) + '&len=' + files[i].size).join('&');
        const body = new Blob(run.map((i) => files[i]));
        const p = await retry(() => api('PUT', '/up/' + id + '/m?' + q, body), row);
        if (!p.ok) throw new Error((run.length === 1 ? name + ': ' : '') + (p.j.error || 'refused'));
        sent += bytes;
        k += run.length;
        row.set(k, all.length, 'Packing on the server · ' + Math.min(k, j.pages.length) + ' of ' + j.pages.length);
        overall();
        continue;
      } else {
        // A big one (a video) goes in pieces, each at the offset the server
        // has, so a dropped connection costs a piece and the bar moves.
        let at = 0;
        while (at < f.size) {
          await waitWhilePaused();
          if (stop) throw new Error('cancelled');
          const end = Math.min(at + CHUNK, f.size);
          const p = await retry(() => api('PUT', to + '&at=' + at + '&size=' + f.size, f.slice(at, end)), row);
          if (p.status === 409 && p.j.error === 'already in this pack') {
            sent += f.size - at;
            break;
          }
          if (p.j.received === undefined) throw new Error(name + ': ' + (p.j.error || 'refused'));
          if (row.dropped) {
            row.warn.textContent = 'The connection dropped; carried on from ' + size(p.j.received);
            row.dropped = false;
          }
          sent += p.j.received - at;
          at = p.j.received;
          row.set(k, all.length, 'Packing on the server · ' + name + ' · ' + size(at) + ' of ' + size(f.size));
          overall();
        }
      }
      x++;
      k++;
      row.set(k, all.length, 'Packing on the server · ' + Math.min(k, j.pages.length) + ' of ' + j.pages.length);
      overall();
    }
    return id;
  }

  let batch = '';
  async function send() {
    stop = false;
    paused = false;
    sending = true;
    batch = Math.random().toString(36).slice(2, 12);
    const jobs = plan.jobs.filter((j) => j.on.checked);
    total = jobs.reduce((s, j) => s + j.size, 0);
    sent = 0;
    began = Date.now();
    pausedFor = 0;
    steps(2);
    root.hidden = true;
    headline.textContent = 'Sending ' + jobs.length + ' to ' + ds.to;
    const rows = jobs.map(rowFor);
    review.textContent = '';
    review.append(
      el('section', { class: 'fl-card fl-sending' }, ring, el('span', { class: 'grow' }, headline, detail)),
      el('section', { class: 'fl-card' }, el('h2', { text: 'Files' }), el('div', {}, ...rows.map((r) => r.el))),
    );
    overall();
    const pause = el('button', { class: 'btn', type: 'button', text: 'Pause' });
    pause.addEventListener('click', () => {
      paused = !paused;
      if (paused) pausedAt = Date.now();
      else {
        pausedFor += Date.now() - pausedAt;
        wake?.();
      }
      pause.textContent = paused ? 'Resume' : 'Pause';
      overall();
    });
    const cancel = el('button', { class: 'btn danger', type: 'button', text: 'Cancel' });
    cancel.addEventListener('click', () => {
      stop = true;
      paused = false;
      wake?.();
      cancel.disabled = true;
      pause.disabled = true;
    });
    bar(
      el('span', { class: 'grow' }, el('b', { text: 'Keep this page open' }), el('span', { class: 'dim', text: ' · the worker files everything as one change once it has arrived' })),
      pause,
      cancel,
    );
    const leave = (e) => {
      e.preventDefault();
    };
    addEventListener('beforeunload', leave);
    const done = [];
    const failed = [];
    let cancelled = 0;
    // A few at once: one file's round trips overlap another's bytes.
    let next = 0;
    const lane = async () => {
      while (next < jobs.length) {
        const k = next++;
        await one(jobs[k], rows[k]);
      }
    };
    const one = async (j, row) => {
      if (stop) {
        cancelled++;
        row.set(0, 1, 'Cancelled');
        return;
      }
      try {
        const id = j.kind === 'pack' ? await sendPack(j, row) : await sendFile(j, row);
        const d = await retry(() => api('POST', '/up/' + id + '/done'), row);
        if (!d.ok) throw new Error(d.j.error || 'refused');
        row.set(1, 1, j.kind === 'pack' ? 'Packed on the server · ' + holds(j) : 'Sent');
        done.push({ upload: id, path: j.path, name: landing(j), job: j });
      } catch (e) {
        if (stop) {
          cancelled++;
          row.set(0, 1, 'Cancelled');
        } else {
          failed.push({ name: j.name, why: e.message });
          row.el.classList.add('failed');
          row.state.textContent = 'Not sent: ' + e.message;
        }
      }
    };
    await Promise.all(Array.from({ length: Math.min(AT_ONCE, jobs.length) }, lane));
    // Filed in the order of the review, whichever arrived first.
    const order = new Map(jobs.map((j, k) => [j, k]));
    done.sort((a, b) => order.get(a.job) - order.get(b.job));
    for (const d of done) delete d.job;
    for (const r of plan.refused) failed.push({ name: items[r.file].path, why: r.why, refused: true });
    detail.textContent = 'Handing it to the worker…';
    const c = await api(
      'POST',
      '/up/commit',
      JSON.stringify({ library: plan.library, batch, jobs: done, failed, cancelled, ignored: plan.ignored.length }),
    );
    removeEventListener('beforeunload', leave);
    sending = false;
    finished(c, done.length);
  }

  function finished(c, n) {
    // What was sent is done: the next drop starts a new list.
    files = [];
    items = [];
    unread = [];
    seen = new Set();
    off = new Set();
    plan = null;
    review.textContent = '';
    root.hidden = false;
    steps(0);
    root.querySelector('[data-drop-title]').textContent = 'Drop more files or folders here';
    bar();
    if (!c.ok) {
      review.append(
        el('div', { class: 'note danger', role: 'alert' }, el('span', { class: 'grow', text: 'The drop could not be handed over: ' + (c.j.error || c.status) })),
      );
      return;
    }
    const state = c.j.state;
    const text =
      state === 'done'
        ? c.j.message || 'Added ' + n + (n === 1 ? ' file' : ' files') + ' to ' + ds.to + '.'
        : state === 'failed'
          ? 'Adding to ' + ds.to + ' failed: ' + (c.j.message || 'see Jobs')
          : 'Sent: the worker is filing ' + n + (n === 1 ? ' file' : ' files') + ' into ' + ds.to + '.';
    const note = el('div', { class: 'note' + (state === 'failed' ? ' danger' : state === 'done' ? '' : ' info'), role: 'status' }, el('span', { class: 'grow', text }));
    if (state === 'done' && c.j.op) {
      note.append(el('form', { method: 'post', action: '/jobs/' + c.j.op + '/undo' }, el('button', { type: 'submit', text: 'Undo' })));
    } else if (c.j.op) {
      note.append(el('a', { href: '/jobs', text: 'Jobs' }));
    }
    note.append(el('a', { href: '/uploads', text: 'Upload log' }));
    note.append(el('a', { href: ds.back, text: 'Back to ' + ds.to }));
    review.append(note);
  }
}
