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
