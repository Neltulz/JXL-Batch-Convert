# JXL Batch Convert

The root project is the Tauri 2, Svelte 5, TypeScript and Rust migration. It converts many common image formats and supports output collision policies, advanced encoding options, and verified original-file actions. Format layouts and available options still vary: unsupported inputs are reported and their originals are kept. Automatic moves, recycling and deletion support byte-reconstructed JPEGs and static 8-bit RGB PNGs with explicit sRGB, no extra metadata, and a verified match for every pixel and the rendering intent. PNG inspection is limited to 64 MiB each for encoded and decoded data. Other formats and uncertain results follow the protected settings where supported. New settings keep originals. The Electron version remains available for features not yet ported.

The working Electron application and its development launchers are preserved in [_OLD_Electron_Version](_OLD_Electron_Version/README.md). On Windows, `_OLD_Electron_Version/Run-JXL.cmd` starts that version.

Built Windows installers and their SHA-256 files are copied into the project-root `installers` folder. Earlier installers and their checksums are moved into `installers/_OLD`.

For Tauri development on Windows, double-click `Run-JXL-Dev.cmd` or run `.\Run-JXL-Dev.ps1`. Install Node.js, Rust and the Windows Tauri prerequisites, then run `npm ci` first. Use `.\Run-JXL-Dev.ps1 -Check` to check the launcher prerequisites without opening the application. JavaScript packages, npm cache and Cargo dependencies are kept in this project directory by the provided configuration and wrapper. Rust and the Windows system build tools remain prerequisites. `npm run check`, `npm run test:ui`, and `npm run test:rust` run the checks without launching a window.

The native image tools are stored locally in `bin/` and ignored by Git. `npm run tools:install` rebuilds or downloads the pinned tools; building the native helpers requires the Windows C++ build tools and vcpkg prerequisites.
