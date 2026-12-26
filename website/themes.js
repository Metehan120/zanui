// Without this, the page shows the first screenshot split down the middle.
const compare = document.querySelector('.compare');
const [dark, light] = compare.querySelectorAll('img');
const slider = compare.querySelector('input');
const views = document.querySelector('.views');
const buttons = [...views.querySelectorAll('button')];
// Taken from the page, since the deployed site keeps the screenshots at another path.
const folder = dark.src.slice(0, dark.src.lastIndexOf('/') + 1);

const update = () => {
  compare.style.setProperty('--split', `${slider.value}%`);
  slider.setAttribute('aria-valuetext', `${slider.value}% light theme`);
};
const slideTo = (event) => {
  const { left, width } = compare.getBoundingClientRect();
  slider.value = (100 * (event.clientX - left)) / width;
  update();
};
compare.addEventListener('pointerdown', (event) => {
  if (!event.isPrimary || event.button !== 0) return;
  compare.setPointerCapture(event.pointerId);
  slideTo(event);
});
compare.addEventListener('pointermove', (event) => {
  if (compare.hasPointerCapture(event.pointerId)) slideTo(event);
});
slider.addEventListener('input', update);

let shown = 'home';
async function show(view) {
  shown = view;
  for (const button of buttons) {
    button.setAttribute('aria-pressed', String(button.dataset.show === view));
  }
  const files = [`${folder}${view}-dark.webp`, `${folder}${view}.webp`];
  // Both themes change at once, so the halves never show different pages.
  await Promise.allSettled(files.map((src) => Object.assign(new Image(), { src }).decode()));
  if (shown !== view) return;
  [dark.src, light.src] = files;
  const name = buttons.find((button) => button.dataset.show === view).textContent;
  dark.alt = `${name} in the dark theme`;
  light.alt = `The same page in the light theme`;
}
const fromAddress = () => {
  const view = location.hash.slice(1);
  if (view !== shown && buttons.some((button) => button.dataset.show === view)) show(view);
};
for (const button of buttons) {
  button.addEventListener('click', () => {
    history.replaceState(null, '', `#${button.dataset.show}`);
    show(button.dataset.show);
  });
}
addEventListener('hashchange', fromAddress);

document.querySelector('.controls').hidden = false;
slider.hidden = false;
document.querySelector('.hint').hidden = false;
compare.classList.add('ready');
update();
fromAddress();
