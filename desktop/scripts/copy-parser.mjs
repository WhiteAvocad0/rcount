// Copies the shared parser (../parser) into the UI bundle so photo drops work offline.
import { cpSync, rmSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('../../', import.meta.url));
const dest = fileURLToPath(new URL('../ui/parser/', import.meta.url));
rmSync(dest, { recursive: true, force: true });
cpSync(`${root}parser`, dest, { recursive: true });
console.log('parser copied to ui/parser');
