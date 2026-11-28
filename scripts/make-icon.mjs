// Renders the app icon (Fluent brand blue, macOS-style squircle with margin) to icons-src/icon.png
import { Resvg } from '@resvg/resvg-js';
import { mkdirSync, writeFileSync } from 'node:fs';

const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#2886DE"/><stop offset="1" stop-color="#0C3B5E"/>
    </linearGradient>
    <filter id="s" x="-10%" y="-10%" width="120%" height="130%"><feDropShadow dx="0" dy="12" stdDeviation="14" flood-opacity=".28"/></filter>
  </defs>
  <rect x="100" y="100" width="824" height="824" rx="186" fill="url(#g)" filter="url(#s)"/>
  <rect x="100" y="100" width="824" height="824" rx="186" fill="none" stroke="#ffffff" stroke-opacity=".14" stroke-width="4"/>
  <g fill="none" stroke="#fff" stroke-width="56" stroke-linecap="round" stroke-linejoin="round">
    <path d="M330 340 C 250 340 250 400 250 450 C 250 490 230 512 200 512 C 230 512 250 534 250 574 C 250 624 250 684 330 684"/>
    <path d="M694 340 C 774 340 774 400 774 450 C 774 490 794 512 824 512 C 794 512 774 534 774 574 C 774 624 774 684 694 684"/>
  </g>
  <path d="M400 512 H 600 M 540 440 L 616 512 L 540 584" fill="none" stroke="#B4D6FA" stroke-width="52" stroke-linecap="round" stroke-linejoin="round"/>
</svg>`;
mkdirSync('icons-src', { recursive: true });
writeFileSync('icons-src/icon.svg', svg);
writeFileSync('icons-src/icon.png', new Resvg(svg, { fitTo: { mode: 'width', value: 1024 } }).render().asPng());
console.log('icons-src/icon.png written');
