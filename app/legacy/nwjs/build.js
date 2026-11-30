const path = require('path');
const fs = require('fs');
const nwBuilder = require('nw-builder');
const nwbuild = nwBuilder.default;

const buildDir = path.join(process.cwd(), "build");
const sourceBin = path.join(process.cwd(), "bin");
// Destination is in the ROOT build folder (not inside package.nw)
const destBin = path.join(buildDir, "bin");
const sourceIcons = path.join(process.cwd(), "icons");
// Destination is in the ROOT build folder (not inside package.nw)
const destIcons = path.join(buildDir, "icons");

if (fs.existsSync(buildDir)) {
    console.log("Cleaning up old build folder...");
    try {
        fs.rmSync(buildDir, { recursive: true, force: true });
    } catch (e) {
        console.warn("⚠️ Could not clean build folder (files may be in use). Continuing anyway...");
    }
}

const options = {
    mode: "build",
    files: [
        "./package.json",
        "./index.html",
        "./app.js",
        "./styles.css",
        "./icon.ico" // ADD THIS LINE
    ],
    excludes: [
        "./*-installer.exe", // Exclude installer executables from package.nw
        "./build/**", // Exclude build directory
        "./node_modules/**", // Exclude node_modules (we don't need them in production)
        "./*.iss", // Exclude Inno Setup script
        "./*.md", // Exclude markdown files
        "./run-nw.js" // Exclude dev runner script
    ],
    outDir: buildDir,
    platforms: ["win64"],
    // Point to the specific version number
    version: "0.106.0",
    // Use 'sdk' for debugging (includes DevTools), 'normal' for production
    flavor: "sdk",
    // Point this to your local folder containing the NWJS versions
    cacheDir: path.join(__dirname, '..', 'nwjs'),
    app: {
        // This MUST be a string to avoid the error you saw
        icon: path.join(process.cwd(), "icon.ico")
    },
    managedManifest: {
        name: "CreepiosJXL",
        main: "index.html",
        window: {
            title: "Creepio's JXL Batch Convert",
            icon: "icon.ico",
            toolbar: true
        },
        version: "0.0.7"
    }
};

console.log("Starting build process...");

nwbuild(options)
    .then(() => {
        console.log('NW-Builder finished. Starting manual asset injection...');

        // 1. Copy bin folder to ROOT build folder
        if (fs.existsSync(sourceBin)) {
            // We copy to buildDir directly, sitting next to the .exe
            fs.cpSync(sourceBin, destBin, { recursive: true });
            console.log("✅ Binaries moved to build/bin/");
        }

        // 2. Copy icons folder to ROOT build folder
        if (fs.existsSync(sourceIcons)) {
            // We copy to buildDir directly, sitting next to the .exe
            fs.cpSync(sourceIcons, destIcons, { recursive: true });
            console.log("✅ Icons moved to build/icons/");
        }

        // 3. Also copy icons to package.nw for direct access
        const packageNwDir = path.join(buildDir, 'package.nw');
        const packageNwIcons = path.join(packageNwDir, 'icons');
        if (fs.existsSync(sourceIcons)) {
            fs.cpSync(sourceIcons, packageNwIcons, { recursive: true });
            console.log("✅ Icons also copied to package.nw/icons/");
        }

        console.log('Build complete! Binaries and icons are now located relative to the EXE.');
    })
    .catch((error) => {
        console.error("Build failed:", error);
    });
