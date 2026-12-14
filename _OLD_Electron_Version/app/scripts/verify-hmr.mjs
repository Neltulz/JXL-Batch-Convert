import { createServer, loadConfigFromFile } from 'vite';
import { randomUUID } from 'node:crypto';
import { readFile, writeFile, rm } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const config = await loadConfigFromFile(
  { command: 'serve', mode: 'development' },
  join(root, 'electron.vite.config.mts')
);
if (!config?.config.renderer) throw new Error('Renderer configuration not found.');
const manifest = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'));
if (!manifest.scripts.dev.includes('--watch'))
  throw new Error('Main/preload watch mode is not enabled.');
const name = `.hmr-probe-${randomUUID()}.svelte`;
const file = join(root, 'src/renderer/src', name);
await writeFile(file, '<p>HMR initial</p>');
let server;
let socket;
try {
  server = await createServer({
    ...config.config.renderer,
    configFile: false,
    server: { host: '127.0.0.1', port: 0 },
    logLevel: 'error'
  });
  await server.listen();
  const address = server.httpServer.address();
  if (!address || typeof address === 'string') throw new Error('No dev-server port.');
  const host = `127.0.0.1:${address.port}`;
  const messages = [];
  let resolveUpdate;
  let rejectUpdate;
  const update = new Promise((resolve, reject) => {
    resolveUpdate = resolve;
    rejectUpdate = reject;
  });
  socket = new WebSocket(`ws://${host}/?token=${server.config.webSocketToken}`, 'vite-hmr');
  await new Promise((resolve, reject) => {
    socket.addEventListener('error', reject, { once: true });
    socket.addEventListener('message', (event) => {
      const message = JSON.parse(String(event.data));
      messages.push(message);
      if (message.type === 'connected') resolve();
      if (message.type === 'update' && message.updates?.some((entry) => entry.path.includes(name)))
        resolveUpdate(message);
      if (message.type === 'error')
        rejectUpdate(new Error(message.err?.message ?? 'HMR compiler error.'));
    });
  });
  const compiled = await (await fetch(`http://${host}/src/${name}`)).text();
  if (!compiled.includes('import.meta.hot')) throw new Error('Svelte module has no HMR boundary.');
  const timeout = setTimeout(
    () => rejectUpdate(new Error('No HMR update received after editing Svelte source.')),
    10000
  );
  try {
    await writeFile(file, '<p>HMR updated</p>');
    await update;
    const changed = await (await fetch(`http://${host}/src/${name}`)).text();
    if (!changed.includes('HMR updated')) throw new Error('Updated Svelte code was not served.');
    console.log(
      'Verified Svelte HMR over a real localhost WebSocket and file edit; main/preload watch enabled. No GUI launched.'
    );
  } finally {
    clearTimeout(timeout);
  }
} finally {
  socket?.close();
  await server?.close();
  await rm(file, { force: true });
}
