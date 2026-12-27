// Runs before the page is drawn: applies the theme and accent color chosen on the home page.
// They stay in this browser and are never sent anywhere.
const look = {
  get(key) {
    try { return localStorage.getItem(key); } catch { return null; }
  },
  set(key, value) {
    try {
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    } catch { /* Storage is blocked, so the choice lasts until the page closes. */ }
  },
};
{
  const root = document.documentElement;
  const theme = look.get('theme');
  if (theme === 'light' || theme === 'dark') root.dataset.theme = theme;
  const accent = look.get('accent');
  if (/^#[0-9a-f]{6}$/i.test(accent)) root.style.setProperty('--pick', accent);
}
