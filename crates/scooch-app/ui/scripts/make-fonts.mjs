import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const out = join(root, 'src/fonts');
const scratch = mkdtempSync(join(tmpdir(), 'scooch-fonts-'));
mkdirSync(out, { recursive: true });

const latin = 'U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD';

const fonts = [
  { name: 'wordmark', from: '@fontsource-variable/anybody/files/anybody-latin-wdth-normal.woff2', axes: ['wght=800', 'wdth=122'], keep: ['--text=Scooch'] },
  { name: 'text', from: '@fontsource-variable/instrument-sans/files/instrument-sans-latin-wdth-normal.woff2', axes: ['wght=600', 'wdth=100'], keep: [`--unicodes=${latin}`] },
];

try {
  for (const font of fonts) {
    const pinned = join(scratch, `${font.name}.ttf`);
    const target = join(out, `${font.name}.woff2`);
    execFileSync('python3', ['-m', 'fontTools.varLib.instancer', join(root, 'node_modules', font.from), ...font.axes, '-o', pinned], { stdio: 'inherit' });
    execFileSync('python3', ['-m', 'fontTools.subset', pinned, ...font.keep, '--layout-features=kern,liga,calt', '--flavor=woff2', '--no-hinting', '--desubroutinize', `--output-file=${target}`], { stdio: 'inherit' });
    console.log(`${font.name}.woff2 ${statSync(target).size} bytes`);
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
