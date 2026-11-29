// WeaveLab Secure Properties (website). Same Rust code as the desktop app, compiled to WebAssembly:
// crates/secure-props, wrapped by crates/secure-props-wasm. Nothing here talks to a server.
import init, { secureProperties } from './pkg/secure_props_wasm.js';

const $ = (id) => document.getElementById(id);

// ---------- theme (Fluent light / dark, follows the system unless chosen) ----------
const THEMES = ['system', 'light', 'dark'];
const darkMq = window.matchMedia('(prefers-color-scheme: dark)');
let theme = localStorage.getItem('theme') || 'system';
function applyTheme() {
  document.documentElement.dataset.theme = theme === 'dark' || (theme === 'system' && darkMq.matches) ? 'dark' : 'light';
  $('themeBtn').title = 'Theme: ' + theme + ' (click to change)';
}
darkMq.addEventListener('change', applyTheme);
$('themeBtn').onclick = () => { theme = THEMES[(THEMES.indexOf(theme) + 1) % THEMES.length]; localStorage.setItem('theme', theme); applyTheme(); };
applyTheme();

// ---------- secure properties ----------
// key length in UTF-8 bytes, same rules as the Secure Properties Tool
const KEY_RULES = {
  AES: { sizes: [16, 24, 32], text: '16, 24 or 32 characters' },
  Blowfish: { min: 4, max: 56, text: '4 to 56 characters' },
  DES: { sizes: [8], text: 'exactly 8 characters' },
  DESede: { sizes: [24], text: 'exactly 24 characters' },
  RC2: { min: 5, max: 128, text: '5 to 128 characters' },
};
const PLACEHOLDER = {
  value: { encrypt: 'Paste a single value, e.g. my-db-password', decrypt: 'Paste an encrypted value, e.g. ![c8sJ623qIhOo7ZvxH1dadQ==]' },
  yaml: { encrypt: 'Paste YAML, e.g.\ndb:\n  user: admin\n  password: "s3cret"', decrypt: 'Paste YAML with ![…] values' },
  properties: { encrypt: 'Paste .properties, e.g.\ndb.user=admin\ndb.password=s3cret', decrypt: 'Paste .properties with ![…] values' },
  text: { encrypt: 'Paste any text to encrypt as one value', decrypt: 'Paste text that was encrypted as a whole' },
};

// settings are remembered on this device; the key never is
const prefs = Object.assign({ operation: 'encrypt', format: 'value', algorithm: 'AES', mode: 'CBC', randomIv: false }, JSON.parse(localStorage.getItem('secure') || '{}'));
const savePrefs = () => localStorage.setItem('secure', JSON.stringify({ operation: prefs.operation, format: prefs.format, algorithm: prefs.algorithm, mode: prefs.mode, randomIv: prefs.randomIv }));
const ops = document.querySelectorAll('input[name="secOp"]');
$('secFormat').value = prefs.format; $('secAlg').value = prefs.algorithm; $('secMode').value = prefs.mode; $('secRandomIv').checked = prefs.randomIv;

let ready = false;
const keyBytes = () => new TextEncoder().encode($('secKey').value).length;
const keyOk = () => { const r = KEY_RULES[prefs.algorithm], n = keyBytes(); return r.sizes ? r.sizes.includes(n) : n >= r.min && n <= r.max; };

function refresh() {
  ops.forEach((r) => (r.checked = r.value === prefs.operation));
  if (ready) $('secRun').textContent = prefs.operation === 'encrypt' ? 'Encrypt' : 'Decrypt';
  $('secIn').placeholder = PLACEHOLDER[prefs.format][prefs.operation];
  const n = keyBytes(), hint = $('secKeyHint');
  hint.textContent = `${$('secAlg').selectedOptions[0].textContent} needs a key of ${KEY_RULES[prefs.algorithm].text}` + (n ? ` · ${n} entered` : '');
  hint.classList.toggle('warn', n > 0 && !keyOk());
  $('secCopy').disabled = !$('secOut').value;
}
function notes(list, isErr) { const el = $('secNotes'); el.textContent = list.join('\n'); el.className = 'log' + (list.length ? (isErr ? ' err' : ' info') : ''); }

function process() {
  if (!ready) return;
  if (!$('secIn').value) return notes(['Paste something into Input first.'], true);
  if (!keyOk()) return notes([$('secKeyHint').textContent], true);
  try {
    const req = { operation: prefs.operation, format: prefs.format, algorithm: prefs.algorithm, mode: prefs.mode, key: $('secKey').value, randomIv: prefs.randomIv, input: $('secIn').value };
    const res = JSON.parse(secureProperties(JSON.stringify(req)));
    $('secOut').value = res.output; $('secCopy').disabled = !res.output;
    const what = prefs.operation === 'encrypt' ? 'encrypted' : 'decrypted';
    $('secMeta').textContent = prefs.format === 'yaml' || prefs.format === 'properties' ? `${res.changed} value${res.changed === 1 ? '' : 's'} ${what}` : what;
    notes(res.notes || [], false);
  } catch (e) {
    $('secOut').value = ''; $('secMeta').textContent = ''; $('secCopy').disabled = true;
    notes([String((e && e.message) || e)], true);
  }
}

/** Fluent copy feedback: the button shows a checkmark and "Copied" for 2 s, and screen readers hear it. */
function confirmCopied(btn) {
  if (!btn._label) btn._label = btn.innerHTML;
  clearTimeout(btn._copiedTimer);
  btn.style.minWidth = btn.offsetWidth + 'px';
  btn.innerHTML = '<svg class="i fill" aria-hidden="true"><use href="#i-check"/></svg>Copied';
  const live = document.querySelector('.live');
  live.textContent = ''; setTimeout(() => { live.textContent = 'Copied to clipboard'; }, 50);
  btn._copiedTimer = setTimeout(() => { btn.innerHTML = btn._label; btn.style.minWidth = ''; }, 2000);
}

ops.forEach((r) => (r.onchange = () => { if (r.checked) { prefs.operation = r.value; savePrefs(); refresh(); } }));
$('secFormat').onchange = () => { prefs.format = $('secFormat').value; savePrefs(); refresh(); };
$('secAlg').onchange = () => { prefs.algorithm = $('secAlg').value; savePrefs(); refresh(); };
$('secMode').onchange = () => { prefs.mode = $('secMode').value; savePrefs(); };
$('secRandomIv').onchange = () => { prefs.randomIv = $('secRandomIv').checked; savePrefs(); };
$('secKey').oninput = refresh;
$('secShowKey').onclick = () => {
  const k = $('secKey'), show = k.type === 'password';
  k.type = show ? 'text' : 'password';
  $('secShowKey').querySelector('use').setAttribute('href', show ? '#i-eyeoff' : '#i-eye');
  $('secShowKey').title = show ? 'Hide key' : 'Show key';
  $('secShowKey').setAttribute('aria-pressed', String(show));
};
$('secRun').onclick = process;
document.addEventListener('keydown', (e) => { if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') { e.preventDefault(); process(); } });
$('secCopy').onclick = async () => {
  if (!$('secOut').value) return;
  try { await navigator.clipboard.writeText($('secOut').value); confirmCopied($('secCopy')); }
  catch (e) { notes(['Copy failed: ' + ((e && e.message) || e)], true); }
};
$('secSwap').onclick = () => {
  if (!$('secOut').value) return;
  $('secIn').value = $('secOut').value; $('secOut').value = ''; $('secMeta').textContent = '';
  prefs.operation = prefs.operation === 'encrypt' ? 'decrypt' : 'encrypt'; savePrefs(); refresh(); notes([], false);
};
$('secRun').title = /Mac|iPhone|iPad/.test(navigator.platform) ? 'Run (⌘ Enter)' : 'Run (Ctrl+Enter)';
refresh();

init().then(() => { ready = true; $('secRun').disabled = false; refresh(); })
  .catch((e) => notes(['Could not load the encryption module: ' + ((e && e.message) || e)], true));
