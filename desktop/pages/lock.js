const $ = (id) => document.getElementById(id);
const call = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args);
const main = document.querySelector('main');

/** Six boxes. A longer PIN is typed into an ordinary field. */
const draw = () => {
  const n = $('pin').value.length;
  $('field').classList.toggle('long', n > 6);
  document.querySelectorAll('#field i').forEach((box, i) => {
    box.classList.toggle('full', i < n);
    box.classList.toggle('next', i === n);
  });
};
// the caret cannot be seen in the boxes, so it stays at the end
const toEnd = () => {
  if ($('pin').value.length <= 6) $('pin').setSelectionRange(9, 9);
};
$('pin').addEventListener('input', () => {
  draw();
  $('msg').textContent = '';
  // only when the PIN is known to be six digits: a longer one would count as a wrong try
  if (window.__PELTYMAIL_SIX_DIGITS__ && /^\d{6}$/.test($('pin').value)) $('form').requestSubmit();
});
for (const e of ['focus', 'click', 'keyup']) $('pin').addEventListener(e, toEnd);
draw();

const seconds = (ms) => `${(ms / 1000).toFixed(1)} s`;
let timer = 0;
const working = (on) => {
  clearInterval(timer);
  main.classList.toggle('busy', on);
  $('go').hidden = $('forgot').hidden = on;
  $('state').hidden = !on;
  if (!on) return;
  const start = performance.now();
  const tick = () => ($('state').textContent = `Decrypting vault… ${seconds(performance.now() - start)}`);
  tick();
  timer = setInterval(tick, 100);
};
// from the app, once the PIN was right; opening the mail comes after that
window.__decrypted = (ms) => {
  clearInterval(timer);
  $('state').textContent = `Vault decrypted in ${seconds(ms)}. Opening your mail…`;
};

$('form').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!$('pin').value || $('go').disabled) return;
  $('msg').textContent = '';
  $('form').classList.remove('wrong');
  $('go').disabled = true;
  working(true);
  try {
    // the app closes this window once the mail window is there
    await call('unlock', { pin: $('pin').value });
    main.classList.add('open');
  } catch (err) {
    working(false);
    $('msg').textContent = String(err);
    $('form').classList.add('wrong');
    $('go').disabled = false;
    $('pin').value = '';
    draw();
    $('pin').focus();
  }
});

const asking = (on) => {
  $('erase').hidden = !on;
  $('form').hidden = $('forgot').hidden = on;
  (on ? $('no') : $('pin')).focus();
};
$('forgot').addEventListener('click', () => asking(true));
$('no').addEventListener('click', () => asking(false));
$('yes').addEventListener('click', () => call('erase'));
