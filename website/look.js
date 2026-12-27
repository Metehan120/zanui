// Runs before the page is drawn: applies the theme, accent color and language the visitor chose.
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

// The home and features pages are also in Turkish and Japanese. Their plain addresses open in the chosen language, or else the browser's.
// The addresses in /tr/ and /ja/ always stay in their own.
const languages = ['en', 'tr', 'ja'];
const browserLanguage = (navigator.languages ?? [navigator.language])
  .map((language) => language.slice(0, 2).toLowerCase())
  .find((language) => languages.includes(language)) ?? 'en';
if (document.querySelector('link[hreflang="tr"]')) {
  // Choosing the browser's own language goes back to following it.
  const keep = (language) => look.set('language', language === browserLanguage ? null : language);
  const current = () => {
    const chosen = look.get('language');
    return languages.includes(chosen) ? chosen : browserLanguage;
  };
  // The menu also puts the choice in the address, since pages opened from a folder don't share storage.
  const picked = new URLSearchParams(location.search).get('lang');
  if (languages.includes(picked)) {
    keep(picked);
    if (current() === picked) history.replaceState(null, '', location.pathname + location.hash);
  }
  const language = languages.includes(picked) ? picked : current();
  if (document.documentElement.lang === 'en' && language !== 'en') {
    document.documentElement.style.visibility = 'hidden';
    location.replace(`${language}/${location.pathname.split('/').pop() || 'index.html'}${location.hash}`);
  }
  addEventListener('click', (event) => {
    const menu = document.querySelector('.lang');
    const link = event.target.closest('.lang a');
    if (link) {
      keep(link.hreflang);
      link.search = `?lang=${link.hreflang}`;
      link.hash = location.hash;
    } else if (!menu.contains(event.target)) {
      menu.open = false;
    }
  });
  addEventListener('keydown', (event) => {
    const menu = document.querySelector('.lang');
    if (event.key !== 'Escape' || !menu.open) return;
    menu.open = false;
    menu.querySelector('summary').focus();
  });
}
