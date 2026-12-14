const { spawn } = require('child_process');
const path = require('path');

// Keep the runtime next to the source folder so the project can be moved.
const nwPath = path.join(__dirname, '..', 'nwjs', 'nwjs-sdk-v0.106.0-win-x64', 'nw.exe');
const appPath = __dirname;

const child = spawn(nwPath, [appPath], {
  cwd: appPath,
  detached: true,
  stdio: 'ignore'
});

child.unref();
process.exit();
