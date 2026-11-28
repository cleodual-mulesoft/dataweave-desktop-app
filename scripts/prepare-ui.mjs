// Copies the Fluent 2 UI (web/index.html) and a local Monaco build into ./ui,
// so the desktop app works fully offline.
import { cpSync, mkdirSync, rmSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const ui = join(root, 'ui');
const monaco = join(root, 'node_modules', 'monaco-editor', 'min', 'vs');
if (!existsSync(monaco)) { console.error('monaco-editor missing: run `npm install` in desktop/'); process.exit(1); }

rmSync(ui, { recursive: true, force: true });
mkdirSync(join(ui, 'vendor'), { recursive: true });
cpSync(join(root, 'web', 'index.html'), join(ui, 'index.html'));
cpSync(monaco, join(ui, 'vendor', 'vs'), { recursive: true, filter: (src) => !/nls\.messages\.(?!en)/.test(src) });
console.log('UI prepared in', ui);
