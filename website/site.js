// The page works without this. It adds the view switcher, the theme and accent pickers, and Copy.
const root = document.documentElement;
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
let chosenTheme = null;

const theme = () => chosenTheme ?? (system.matches ? 'light' : 'dark');
const file = (view) => `${folder}${view}${theme() === 'dark' ? '-dark' : ''}.webp`;
const press = (buttons, isOn) => {
  for (const button of buttons) button.setAttribute('aria-pressed', String(isOn(button)));
};

const themeButtons = document.querySelectorAll('[data-theme-choice]');
function applyTheme() {
  if (chosenTheme) root.dataset.theme = chosenTheme;
  press(themeButtons, (button) => button.dataset.themeChoice === theme());
  for (const img of document.querySelectorAll('img[data-view]')) {
    img.closest('picture').querySelector('source')?.remove();
    const next = file(img.dataset.view);
    if (img.src !== next) img.src = next;
  }
}
for (const button of themeButtons) {
  button.addEventListener('click', () => {
    chosenTheme = button.dataset.themeChoice;
    applyTheme();
  });
}
system.addEventListener('change', applyTheme);

const viewButtons = document.querySelectorAll('[data-show]');
for (const button of viewButtons) {
  const { show } = button.dataset;
  button.addEventListener('pointerenter', () => { new Image().src = file(show); });
  button.addEventListener('click', () => {
    stage.dataset.view = show;
    stage.src = file(show);
    stage.alt = alts[show];
    press(viewButtons, (other) => other === button);
  });
}
document.querySelector('.controls').hidden = false;
applyTheme();

const swatches = document.querySelector('.swatches');
const colors = {
  Mint: '#83e6c5', Blue: '#6eb2ff', Purple: '#b296ff', Pink: '#ff8dc4',
  Red: '#ff7c7c', Orange: '#ffa461', Yellow: '#f0d05f', Green: '#89d670',
};
const custom = document.createElement('label');
custom.innerHTML = '<span aria-hidden="true">+</span><input type="color" value="#5ad1e6" aria-label="Your own color">';
const pick = (color, chosen) => {
  root.style.setProperty('--pick', color);
  press(swatches.querySelectorAll('button'), (button) => button === chosen);
  custom.classList.toggle('chosen', chosen === custom);
};
for (const [name, color] of Object.entries(colors)) {
  const button = document.createElement('button');
  button.type = 'button';
  button.title = name;
  button.setAttribute('aria-label', name);
  button.setAttribute('aria-pressed', String(name === 'Mint'));
  button.style.setProperty('--swatch', color);
  button.addEventListener('click', () => pick(color, button));
  swatches.append(button);
}
custom.querySelector('input').addEventListener('input', (event) => {
  custom.style.setProperty('--swatch', event.target.value);
  pick(event.target.value, custom);
});
swatches.append(custom);
swatches.hidden = false;

const copy = document.getElementById('copy');
if (navigator.clipboard) {
  copy.hidden = false;
  copy.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(document.querySelector('.terminal code').textContent);
      copy.textContent = 'Copied';
    } catch {
      copy.textContent = 'Couldn’t copy';
    }
    setTimeout(() => { copy.textContent = 'Copy'; }, 1800);
  });
}
