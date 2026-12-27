// The page works without this. It adds the view switcher, the theme and accent pickers, full-size screenshots, and Copy.
// The choices are kept by look.js, which every page loads.
const root = document.documentElement;
// The page's own texts are in its HTML. These are the ones added here.
const words = {
  tr: {
    'Home, with a featured title above a shelf of trending anime': 'Ana sayfa: öne çıkan bir eser ve altında trend animelerin rafı',
    'Discover, with a grid of trending anime posters': 'Keşfet: trend animelerin posterleri',
    'Filters open over the Discover results': 'Keşfet sonuçlarının üzerinde açık filtreler',
    'A grid of popular characters': 'Popüler karakterler',
    'Airing Calendar, with a month of episodes over their artwork': 'Yayın Takvimi: bir ayın bölümleri, görsellerinin üzerinde',
    'The manga reader, with its controls in a panel beside the page': 'Manga okuyucu: denetimler sayfanın yanındaki panelde',
    'Appearance settings, with theme, accent color and font': 'Görünüm ayarları: tema, vurgu rengi ve yazı tipi',
    'Screenshot at full size': 'Tam boyutlu ekran görüntüsü',
    Close: 'Kapat', Copy: 'Kopyala', Copied: 'Kopyalandı', 'Couldn’t copy': 'Kopyalanamadı',
    'Your own color': 'Kendi renginiz',
    Mint: 'Nane yeşili', Blue: 'Mavi', Purple: 'Mor', Pink: 'Pembe', Red: 'Kırmızı', Orange: 'Turuncu', Yellow: 'Sarı', Green: 'Yeşil',
  },
  ja: {
    'Home, with a featured title above a shelf of trending anime': 'ホーム画面。注目作品の下に、話題のアニメが並んでいる',
    'Discover, with a grid of trending anime posters': '探索画面。話題のアニメのポスターが並んでいる',
    'Filters open over the Discover results': '探索結果の上に開いた絞り込み',
    'A grid of popular characters': '人気キャラクターの一覧',
    'Airing Calendar, with a month of episodes over their artwork': '放送カレンダー。1か月分の放送が画像とともに並んでいる',
    'The manga reader, with its controls in a panel beside the page': 'マンガリーダー。ページの横に操作パネルがある',
    'Appearance settings, with theme, accent color and font': '外観の設定。テーマ、アクセントカラー、フォント',
    'Screenshot at full size': '原寸のスクリーンショット',
    Close: '閉じる', Copy: 'コピー', Copied: 'コピーしました', 'Couldn’t copy': 'コピーできませんでした',
    'Your own color': '好きな色',
    Mint: 'ミント', Blue: '青', Purple: '紫', Pink: 'ピンク', Red: '赤', Orange: 'オレンジ', Yellow: '黄', Green: '緑',
  },
}[root.lang] ?? {};
const say = (text) => words[text] ?? text;
const stage = document.getElementById('stage');
// Taken from the page, since the deployed site keeps the screenshots at another path.
const folder = stage.src.slice(0, stage.src.lastIndexOf('/') + 1);
const system = matchMedia('(prefers-color-scheme: light)');
const alts = {
  home: 'Home, with a featured title above a shelf of trending anime',
  discover: 'Discover, with a grid of trending anime posters',
  filters: 'Filters open over the Discover results',
  characters: 'A grid of popular characters',
  calendar: 'Airing Calendar, with a month of episodes over their artwork',
  reader: 'The manga reader, with its controls in a panel beside the page',
  settings: 'Appearance settings, with theme, accent color and font',
};
let chosenTheme = root.dataset.theme ?? null;

const theme = () => chosenTheme ?? (system.matches ? 'light' : 'dark');
const file = (view) => `${folder}${view}${theme() === 'dark' ? '-dark' : ''}.webp`;
const press = (buttons, isOn) => {
  for (const button of buttons) button.setAttribute('aria-pressed', String(isOn(button)));
};

const still = matchMedia('(prefers-reduced-motion: reduce)');
// Shows another screenshot, fading it in over the one before.
async function swap(img, next, fade) {
  const link = img.closest('a');
  if (link.href === next && img.src === next) return;
  link.href = next;
  const { top, bottom } = img.getBoundingClientRect();
  if (fade && !still.matches && bottom > 0 && top < innerHeight) {
    await Object.assign(new Image(), { src: next }).decode().catch(() => {});
    // Something else was chosen while this one loaded.
    if (link.href !== next) return;
    link.style.background = `url("${img.currentSrc}") center / 100% 100%`;
    img.animate({ opacity: [0, 1] }, { duration: 200, easing: 'ease-out' });
  }
  img.src = next;
}

const themeButtons = document.querySelectorAll('[data-theme-choice]');
function applyTheme(fade = true) {
  if (chosenTheme) root.dataset.theme = chosenTheme;
  else delete root.dataset.theme;
  press(themeButtons, (button) => button.dataset.themeChoice === theme());
  for (const img of document.querySelectorAll('img[data-view]')) {
    img.closest('picture').querySelector('source')?.remove();
    swap(img, file(img.dataset.view), fade);
  }
}
for (const button of themeButtons) {
  button.addEventListener('click', () => {
    const choice = button.dataset.themeChoice;
    // Choosing what the system already uses goes back to following it.
    chosenTheme = choice === (system.matches ? 'light' : 'dark') ? null : choice;
    look.set('theme', chosenTheme);
    applyTheme();
  });
}
system.addEventListener('change', () => applyTheme());

const viewButtons = document.querySelectorAll('[data-show]');
for (const button of viewButtons) {
  const { show } = button.dataset;
  button.addEventListener('pointerenter', () => { new Image().src = file(show); });
  button.addEventListener('click', () => {
    stage.dataset.view = show;
    swap(stage, file(show), true);
    stage.alt = say(alts[show]);
    press(viewButtons, (other) => other === button);
    button.scrollIntoView({ block: 'nearest', inline: 'center' });
  });
}
document.querySelector('.controls').hidden = false;
applyTheme(false);

const full = document.createElement('dialog');
full.className = 'full';
full.setAttribute('aria-label', say('Screenshot at full size'));
full.innerHTML = '<button type="button"></button><div tabindex="0"><img alt=""></div>';
full.addEventListener('click', (event) => {
  if (!event.target.closest('div')) full.close();
});
full.querySelector('button').textContent = say('Close');
document.body.append(full);
for (const link of document.querySelectorAll('.shot')) {
  link.addEventListener('click', (event) => {
    if (event.ctrlKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    const shot = full.querySelector('img');
    shot.src = link.href;
    shot.alt = link.querySelector('img').alt;
    full.showModal();
  });
}

const swatches = document.querySelector('.swatches');
const colors = {
  Mint: '#83e6c5', Blue: '#6eb2ff', Purple: '#b296ff', Pink: '#ff8dc4',
  Red: '#ff7c7c', Orange: '#ffa461', Yellow: '#f0d05f', Green: '#89d670',
};
const custom = document.createElement('label');
custom.innerHTML = '<span aria-hidden="true">+</span><input type="color" value="#5ad1e6">';
custom.querySelector('input').setAttribute('aria-label', say('Your own color'));
const pick = (color, chosen) => {
  root.style.setProperty('--pick', color);
  look.set('accent', color === colors.Mint ? null : color);
  press(swatches.querySelectorAll('button'), (button) => button === chosen);
  custom.classList.toggle('chosen', chosen === custom);
};
for (const [name, color] of Object.entries(colors)) {
  const button = document.createElement('button');
  button.type = 'button';
  button.title = say(name);
  button.setAttribute('aria-label', say(name));
  button.setAttribute('aria-pressed', 'false');
  button.style.setProperty('--swatch', color);
  button.addEventListener('click', () => pick(color, button));
  swatches.append(button);
}
custom.querySelector('input').addEventListener('input', (event) => {
  custom.style.setProperty('--swatch', event.target.value);
  pick(event.target.value, custom);
});
swatches.append(custom);
const kept = root.style.getPropertyValue('--pick') || colors.Mint;
const preset = Object.values(colors).indexOf(kept);
if (preset < 0) {
  custom.querySelector('input').value = kept;
  custom.style.setProperty('--swatch', kept);
}
pick(kept, swatches.querySelectorAll('button')[preset] ?? custom);
swatches.hidden = false;

const copy = document.getElementById('copy');
if (navigator.clipboard) {
  copy.hidden = false;
  copy.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(document.querySelector('.terminal code').textContent);
      copy.textContent = say('Copied');
    } catch {
      copy.textContent = say('Couldn’t copy');
    }
    setTimeout(() => { copy.textContent = say('Copy'); }, 1800);
  });
}
