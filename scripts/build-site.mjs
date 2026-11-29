// Builds the Secure Properties website into site/dist:
//   1. compiles crates/secure-props-wasm to WebAssembly and runs wasm-bindgen,
//   2. fills site/template.html with the Fluent 2 styles and icons from web/index.html
//      (one source of truth for the look of the desktop dialog and the website).
// Needs: rustup target add wasm32-unknown-unknown, and wasm-bindgen-cli of the same version
// as the wasm-bindgen crate (crates/secure-props-wasm/Cargo.toml).
import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync, statSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { homedir } from 'node:os';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const crates = join(root, 'crates');
const dist = join(root, 'site', 'dist');
const run = (cmd, args, cwd, env) => execFileSync(cmd, args, { cwd, stdio: 'inherit', env: { ...process.env, ...env } });

// keep local folder paths (home directory, user name, checkout location) out of the shipped module
// (rustc uses the last matching prefix, so the home directory catch-all comes first)
const cargoHome = process.env.CARGO_HOME || join(homedir(), '.cargo');
const remap = [[homedir(), '~'], [join(cargoHome, 'registry', 'src'), 'deps'], [join(cargoHome, 'git', 'checkouts'), 'deps'], [root, 'src']];
const rustflags = remap.map(([from, to]) => `--remap-path-prefix=${from}=${to}`).join('\x1f');
run('cargo', ['build', '-p', 'secure-props-wasm', '--target', 'wasm32-unknown-unknown', '--release', '--locked'], crates, { CARGO_ENCODED_RUSTFLAGS: rustflags });
rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });
run('wasm-bindgen', ['--target', 'web', '--no-typescript', '--remove-name-section', '--remove-producers-section', '--out-name', 'engine', '--out-dir', join(dist, 'pkg'),
  join(crates, 'target', 'wasm32-unknown-unknown', 'release', 'secure_props_wasm.wasm')], root);

// styles and icons from the desktop UI
const app = readFileSync(join(root, 'web', 'index.html'), 'utf8');
const css = app.slice(app.indexOf('<style>') + 7, app.indexOf('</style>'));
const section = (start, end) => { const a = css.indexOf(start), b = css.indexOf(end, a); if (a < 0 || b < 0) throw new Error('CSS section not found: ' + start); return css.slice(a, b); };
const styles = [
  section('/* ---------- Fluent 2 design tokens', '/* ---------- App bar'),
  section('/* ---------- App bar', '/* ---------- Switch'),
  section('/* ---------- Switch', '/* ---------- Status badge'),
  section('/* ---------- MessageBar', '/* ---------- Dialog'),
  section('/* ---------- Dialog', '/* ---------- Tooltip'),
].join('\n');
const icons = ['i-lock', 'i-eye', 'i-eyeoff', 'i-swap', 'i-check', 'i-copy', 'i-theme'].map((id) => {
  const m = app.match(new RegExp(`\\s*<symbol id="${id}"[\\s\\S]*?</symbol>`));
  if (!m) throw new Error('icon not found: ' + id);
  return m[0];
}).join('') + '\n';

const page = readFileSync(join(root, 'site', 'template.html'), 'utf8').replace('/*CSS*/', () => styles).replace('<!--SYMS-->', () => icons);
writeFileSync(join(dist, 'index.html'), page);
cpSync(join(root, 'site', 'app.js'), join(dist, 'app.js'));
writeFileSync(join(dist, '.nojekyll'), '');

const kb = (p) => (statSync(join(dist, p)).size / 1024).toFixed(0) + ' KB';
console.log(`Site built in ${dist}: index.html ${kb('index.html')}, wasm ${kb('pkg/engine_bg.wasm')}`);
