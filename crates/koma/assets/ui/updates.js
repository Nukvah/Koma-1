// The Updates page while an update is on its way: how far the download is,
// then waiting for the newer Koma-1 to answer, which is not at all while its
// files are replaced.
const box = document.querySelector('[data-update]');
if (box) {
  const was = box.dataset;
  const look = async () => {
    try {
      const r = await fetch('/updates/state', { cache: 'no-store' });
      if (r.ok) {
        const now = await r.json();
        if (now.version !== was.version) return location.replace('/updates?done=installed');
        if (now.step !== was.step) return location.replace('/updates');
        const bar = box.querySelector('.bar');
        if (bar) {
          bar.style.setProperty('--p', now.percent);
          box.querySelector('[data-percent]').textContent = `${now.percent}%`;
        }
      }
    } catch { /* being replaced */ }
    setTimeout(look, was.step === 'downloading' ? 700 : 2000);
  };
  setTimeout(look, 700);
}
