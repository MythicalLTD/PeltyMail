const $ = (id) => document.getElementById(id);
const call = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args);
const main = document.querySelector('main');

$('form').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!$('pin').value || $('go').disabled) return;
  $('msg').textContent = '';
  $('form').classList.remove('wrong');
  $('go').disabled = true;
  main.classList.add('busy');
  try {
    // the app closes this window once the mail window is there
    await call('unlock', { pin: $('pin').value });
    main.classList.add('open');
  } catch (err) {
    $('msg').textContent = String(err);
    $('form').classList.add('wrong');
    $('go').disabled = false;
    $('pin').select();
    $('pin').focus();
  }
  main.classList.remove('busy');
});

const asking = (on) => {
  $('erase').hidden = !on;
  $('form').hidden = $('forgot').hidden = on;
  (on ? $('no') : $('pin')).focus();
};
$('forgot').addEventListener('click', () => asking(true));
$('no').addEventListener('click', () => asking(false));
$('yes').addEventListener('click', () => call('erase'));
