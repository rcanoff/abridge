const menu = document.querySelector('.menu');
const nav = document.getElementById('navigation');
menu.hidden = false;

function closeMenu() {
  menu.setAttribute('aria-expanded', 'false');
}

menu.addEventListener('click', () => {
  menu.setAttribute('aria-expanded', menu.getAttribute('aria-expanded') !== 'true');
});
document.addEventListener('click', event => {
  if (!menu.contains(event.target)) closeMenu();
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    closeMenu();
    menu.focus();
  }
});
document.addEventListener('focusin', event => {
  if (!menu.contains(event.target) && !nav.contains(event.target)) closeMenu();
});

const motion = document.querySelector('.motion');
motion.hidden = false;
motion.addEventListener('click', () => {
  motion.setAttribute('aria-pressed', motion.getAttribute('aria-pressed') !== 'true');
});

for (const block of document.querySelectorAll('.command')) {
  const copy = block.querySelector('.copy');
  const command = block.querySelector('code');
  const feedback = block.querySelector('[role=status]');
  let timer;
  copy.hidden = false;
  copy.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(command.textContent);
      feedback.textContent = 'Copied';
    } catch {
      window.getSelection().selectAllChildren(command);
      feedback.textContent = 'Press ⌘C to copy';
    }
    clearTimeout(timer);
    timer = setTimeout(() => { feedback.textContent = ''; }, 2500);
  });
}
