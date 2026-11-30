import { Resvg } from '@resvg/resvg-js';
import { readFile, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const vector = await readFile(join(root, 'assets/icon.svg'));
const png = new Resvg(vector, { fitTo: { mode: 'width', value: 256 } }).render().asPng();
// ICO can contain a PNG payload. Zero width/height bytes represent 256 pixels.
const header = Buffer.alloc(22);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(1, 4);
header.writeUInt16LE(1, 10);
header.writeUInt16LE(32, 12);
header.writeUInt32LE(png.length, 14);
header.writeUInt32LE(22, 18);
await writeFile(join(root, 'icon.ico'), Buffer.concat([header, png]));
