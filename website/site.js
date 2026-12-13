const shot = document.querySelector('#shot');
const caption = document.querySelector('.caption');
const choices = document.querySelectorAll('.features button');
const reduced = matchMedia('(prefers-reduced-motion: reduce)');
let request = 0;
caption.textContent = choices[0].querySelector('span').textContent;

for (const button of choices) {
  button.onclick = async () => {
    const current = ++request;
    const image = new Image();
    image.src = button.dataset.image;
    try {
      await image.decode();
    } catch {
      return;
    }
    if (current !== request) return;
    for (const other of choices) other.setAttribute('aria-pressed', String(other === button));
    shot.src = image.src;
    shot.alt = button.dataset.alt;
    caption.textContent = button.querySelector('span').textContent;
    if (!reduced.matches) shot.animate([{opacity: .68}, {opacity: 1}], {duration: 190, easing: 'ease-out'});
  };
}

const zoom = document.querySelector('#zoom');
document.querySelector('#enlarge').onclick = () => {
  const full = zoom.querySelector('img');
  full.src = shot.src;
  full.alt = shot.alt;
  zoom.showModal();
  zoom.scrollTo(0, 0);
};
zoom.onclick = event => {
  if (event.target !== zoom.querySelector('img')) zoom.close();
};

const copy = document.querySelector('#copy');
let timer;
copy.onclick = async () => {
  const code = document.querySelector('#commands');
  const label = copy.querySelector('span');
  try {
    await navigator.clipboard.writeText(code.textContent);
    label.textContent = 'Copied';
  } catch {
    const range = document.createRange();
    range.selectNodeContents(code);
    getSelection().removeAllRanges();
    getSelection().addRange(range);
    label.textContent = 'Select Copy';
  }
  clearTimeout(timer);
  timer = setTimeout(() => { label.textContent = 'Copy'; }, 2400);
};

const filters = document.querySelector('.filters');
const entries = document.querySelectorAll('.catalog article');
filters.hidden = false;
filters.addEventListener('click', event => {
  const button = event.target.closest('button');
  if (!button) return;
  const group = button.dataset.group;
  for (const option of filters.children) option.setAttribute('aria-pressed', String(option === button));
  for (const entry of entries) entry.hidden = group !== 'all' && entry.dataset.kind !== group;
});

const divider = document.querySelector('.panes input');
divider.oninput = () => divider.parentElement.style.setProperty('--left', divider.value + '%');

if (!reduced.matches && 'IntersectionObserver' in window) {
  const observer = new IntersectionObserver(items => {
    for (const {target, isIntersecting} of items) {
      if (!isIntersecting) continue;
      observer.unobserve(target);
      target.animate([{opacity: 0, translate: '0 10px'}, {opacity: 1, translate: '0 0'}],
        {duration: 230, fill: "backwards", delay: target.matches(".reply") ? 200 : target.matches(".message") ? 60 : 0, easing: 'ease-out'});
    }
  });
  document.querySelectorAll('.integrations, .sample, .message, .reply, .library h2, .setup, .faq').forEach(el => observer.observe(el));
}
