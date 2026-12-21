// Apply the saved appearance before the first paint, including on the guides.
const systemTheme = matchMedia('(prefers-color-scheme: dark)');
const themeKey = 'abridge-appearance';
let preference = 'system';
try {
  const saved = localStorage.getItem(themeKey);
  if (saved === 'light' || saved === 'dark') preference = saved;
} catch { /* Storage is optional in private windows. */ }

function applyTheme() {
  const dark = preference === 'system' ? systemTheme.matches : preference === 'dark';
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  for (const source of document.querySelectorAll('picture[data-title] source')) {
    source.media = dark ? 'all' : 'not all';
  }
}
applyTheme();
systemTheme.addEventListener('change', applyTheme);

document.addEventListener('DOMContentLoaded', () => {
  const picker = document.createElement('fieldset');
  picker.className = 'switch appearance';
  picker.innerHTML = `
    <legend class="sr-only">Appearance</legend>
    <label title="Light">
      <input type="radio" name="theme" value="light" aria-label="Light">
      <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></svg>
    </label>
    <label title="Dark">
      <input type="radio" name="theme" value="dark" aria-label="Dark">
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 13A9 9 0 0 1 11 3a9 9 0 1 0 10 10Z"/></svg>
    </label>
    <label title="System">
      <input type="radio" name="theme" value="system" aria-label="System">
      <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="13" rx="2"/><path d="M12 17v3m-4 0h8"/></svg>
    </label>`;
  picker.querySelector(`[value="${preference}"]`).checked = true;
  picker.addEventListener('change', event => {
    preference = event.target.value;
    applyTheme();
    try { localStorage.setItem(themeKey, preference); } catch { /* Keep the tab preference. */ }
  });
  document.querySelector('.topbar > a:last-child').before(picker);
  applyTheme();

  const pictures = [...document.querySelectorAll('main picture[data-title]')];
  if (!pictures.length) return;
  const viewer = document.createElement('dialog');
  viewer.className = 'viewer';
  viewer.setAttribute('aria-label', 'ABridge screenshots');
  viewer.innerHTML = `
    <div><button type="button" aria-label="Previous screenshot">←</button>
    <strong aria-live="polite"></strong>
    <button type="button" aria-label="Next screenshot">→</button>
    <button type="button" aria-label="Close screenshot" autofocus>×</button></div>
    <section></section>`;
  document.body.append(viewer);
  const [previous, next, close] = viewer.querySelectorAll('button');
  let current = 0;
  function display(index) {
    current = (index + pictures.length) % pictures.length;
    const picture = pictures[current].cloneNode(true);
    picture.querySelector('img').loading = 'eager';
    viewer.querySelector('section').replaceChildren(picture);
    viewer.querySelector('strong').textContent = picture.dataset.title;
  }
  previous.hidden = next.hidden = pictures.length === 1;
  previous.onclick = () => display(current - 1);
  next.onclick = () => display(current + 1);
  close.onclick = () => viewer.close();
  viewer.addEventListener('click', event => {
    if (event.target === viewer) viewer.close();
  });
  viewer.addEventListener('keydown', event => {
    if (event.key === 'ArrowLeft') previous.click();
    if (event.key === 'ArrowRight') next.click();
  });
  pictures.forEach((picture, index) => {
    const image = picture.querySelector('img');
    let link = picture.closest('a');
    if (!link) {
      link = document.createElement('a');
      picture.before(link);
      link.append(picture);
    }
    link.setAttribute('aria-haspopup', 'dialog');
    const sync = () => { link.href = image.currentSrc || image.src; };
    image.addEventListener('load', sync);
    sync();
    link.addEventListener('click', event => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      display(index);
      viewer.showModal();
    });
  });
});
