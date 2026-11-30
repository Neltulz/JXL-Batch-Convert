// NW.js modules
const fs = require('fs');
const path = require('path');
const { execFile, exec } = require('child_process');
// const drivelist = require('drivelist'); // Temporarily disabled due to module issues

// Try to load JSON5, fallback to regular JSON if not available
let JSON5;
try {
  JSON5 = require('json5');
} catch (e) {
  JSON5 = JSON; // Fallback to regular JSON
}


// Get current app version from package.json
const appVersion = nw.App.manifest.version;

// Configuration file path
const configFile = path.join(path.dirname(nw.App.dataPath), 'jxl_config.json5');

// Set initial window size based on screen resolution
function setInitialWindowSize() {
  const win = nw.Window.get();
  const screenWidth = window.screen.availWidth;
  const screenHeight = window.screen.availHeight;

  // Check if desktop permits 1600x1000 with some padding for taskbars
  if (screenWidth >= 1650 && screenHeight >= 1050) {
    win.resizeTo(1600, 1000);
  } else {
    win.resizeTo(1024, 768);
  }
  win.setMinimumSize(1024, 768);
  win.setPosition('center');
}

// Global variables
let config = {};
let droppedFiles = [];
let isConverting = false;
let abortConversion = false;
let currentModalPath = '';

// Path logic that works for Dev, Portable, and Installer
function getCjxlPath() {
  const rootPath = process.cwd(); // Works for 'npm start'
  const exePath = path.dirname(process.execPath); // Works for .exe builds

  const devPath = path.join(rootPath, 'bin', 'cjxl.exe');
  const prodPath = path.join(exePath, 'bin', 'cjxl.exe');

  return fs.existsSync(prodPath) ? prodPath : devPath;
}

/**
 * Returns the absolute path to the app's root directory,
 * whether running in Dev, Portable, or Installed mode.
 */
function getAppRoot() {
  // Better detection: check if we're running from inside a package.nw directory
  // In production, process.cwd() will be something like C:\Path\To\App\package.nw
  // In development, process.cwd() will be the project root
  const currentDir = process.cwd();
  const execDir = path.dirname(process.execPath);

  // Check if we're in development (project root) or production (built app)
  // In development: cwd is project root, execPath might be different
  // In production: cwd is usually the exe directory or package.nw
  const isDev = !currentDir.includes('package.nw') && fs.existsSync(path.join(currentDir, 'package.json'));

  const appRoot = isDev ? currentDir : execDir;

  console.log('[VERBOSE] getAppRoot():');
  console.log('  - Current working directory:', currentDir);
  console.log('  - Executable directory:', execDir);
  console.log('  - Is dev mode:', isDev);
  console.log('  - App root:', appRoot);

  return appRoot;
}

// Default configuration
const defaultConfig = {
  version: appVersion,
  cjxlPath: getCjxlPath(),
  selectedPreset: "Middle Road (VarDCT D1.5)",
  jxl_distance: "1.5",
  jxl_effort: 5,
  jxl_max_parallel_jobs: 8,
  jxl_force_vardct: true,
  jxl_enable_progressive: false,
  jxl_add_noise: false,
  jxl_noise_iso: "10",
  appendNamesWithInfo: true,
  autoSetPath: true,
  jxl_jpeg_fallback: true,
  fileExistsAction: "Overwrite",
  outputMode: "Subfolder",
  specificPath: "",
  subfolderName: "jxl_output",
  theme: "Dark",
  winX: 100,
  winY: 100
};

// DOM elements
const elements = {};

// Update icon paths to work in both dev and built environments
function updateIconPaths() {
  console.log('[VERBOSE] updateIconPaths() called');
  const iconElements = document.querySelectorAll('.theme-icon');
  console.log('[VERBOSE] Found', iconElements.length, 'theme-icon elements');

  // In built apps, icons are available at relative paths from the package.nw root
  // In dev apps, they're at the project root
  const isDev = !process.cwd().includes('package.nw') && require('fs').existsSync('package.json');

  iconElements.forEach((icon, index) => {
    const originalSrc = icon.getAttribute('src');
    console.log(`[VERBOSE] Icon ${index + 1}: original src = "${originalSrc}"`);
    console.log(`[VERBOSE] Icon ${index + 1}: is dev mode = ${isDev}`);

    if (originalSrc && originalSrc.startsWith('icons/')) {
      // In built apps, the HTML is loaded from package.nw/, so relative paths work
      // In dev apps, the paths should already be correct
      if (!isDev) {
        // For built apps, verify the icon exists in package.nw/icons/
        const packageNwIconPath = path.join(process.cwd(), originalSrc);
        const fs = require('fs');
        const exists = fs.existsSync(packageNwIconPath);
        console.log(`[VERBOSE] Icon ${index + 1}: checking path "${packageNwIconPath}", exists = ${exists}`);

        if (!exists) {
          console.warn(`[VERBOSE] Icon ${index + 1}: file not found in package.nw, keeping original src`);
        } else {
          console.log(`[VERBOSE] Icon ${index + 1}: using relative path (already correct for built app)`);
        }
      } else {
        console.log(`[VERBOSE] Icon ${index + 1}: in dev mode, path should already be correct`);
      }
    } else {
      console.log(`[VERBOSE] Icon ${index + 1}: src doesn't start with 'icons/', skipping`);
    }
  });

  console.log('[VERBOSE] updateIconPaths() completed - icons should now load correctly');
}

// Initialize the application
function init() {
  console.log('[VERBOSE] Initializing application...');
  console.log('[VERBOSE] Current working directory:', process.cwd());
  console.log('[VERBOSE] Executable path:', process.execPath);
  console.log('[VERBOSE] App root path:', getAppRoot());

  // Set initial window size based on screen resolution
  console.log('[VERBOSE] Setting initial window size...');
  setInitialWindowSize();

  // Get all DOM elements
  console.log('[VERBOSE] Getting DOM elements...');
  getElements();

  // Load configuration
  console.log('[VERBOSE] Loading configuration...');
  loadConfig();

  // Update icon paths for correct asset loading
  console.log('[VERBOSE] Updating icon paths...');
  updateIconPaths();

  // Check if cjxl.exe exists at start
  console.log('[VERBOSE] Checking binary existence...');
  checkBinary();

  // Setup event listeners
  console.log('[VERBOSE] Setting up event listeners...');
  setupEventListeners();

  // Apply theme
  console.log('[VERBOSE] Applying theme:', config.theme);
  setTheme(config.theme);

  // Restore UI state
  console.log('[VERBOSE] Restoring UI state...');
  restoreUIState();

  // Update UI dependencies
  console.log('[VERBOSE] Updating UI dependencies...');
  updateFallbackState();

  // Update UI
  console.log('[VERBOSE] Updating UI elements...');
  updateFileList();
  updateOutputControls();

  // Setup drag and drop
  console.log('[VERBOSE] Setting up drag and drop...');
  setupDragAndDrop();

  console.log('[VERBOSE] Application initialization complete.');
}

// Get DOM elements
function getElements() {
  elements.fileCount = document.getElementById('file-count');
  elements.selectedIndex = -1;
  elements.btnAddFiles = document.getElementById('btn-add-files');
  elements.btnRemove = document.getElementById('btn-remove');
  elements.btnClear = document.getElementById('btn-clear');
  elements.presetSelect = document.getElementById('preset-select');
  elements.distance = document.getElementById('distance');
  elements.effort = document.getElementById('effort');
  elements.maxJobs = document.getElementById('max-jobs');
  elements.forceVardct = document.getElementById('force-vardct');
  elements.progressive = document.getElementById('progressive');
  elements.noise = document.getElementById('noise');
  elements.noiseIso = document.getElementById('noise-iso');
  elements.fallback = document.getElementById('fallback');
  elements.appendNames = document.getElementById('append-names');
  elements.fileExists = document.getElementById('file-exists');
  elements.specificPath = document.getElementById('specific-path');
  elements.browseDir = document.getElementById('browse-dir');
  elements.autoDetermine = document.getElementById('auto-determine');
  elements.setSelected = document.getElementById('set-selected');
  elements.subfolderName = document.getElementById('subfolder-name');
  elements.subfolderPath = document.getElementById('subfolder-path');
  elements.startConversion = document.getElementById('start-conversion');
  elements.logOutput = document.getElementById('log-output');
  elements.clearLog = document.getElementById('clear-log');
  elements.statusText = document.getElementById('status-text');

  // Menu items
  elements.selectCjxl = document.getElementById('select-cjxl');
  elements.openConfigFile = document.getElementById('open-config-file');
  elements.clearCjxlPath = document.getElementById('clear-cjxl-path');
  elements.openUserData = document.getElementById('open-user-data');
  elements.resetSettings = document.getElementById('reset-settings');
  elements.exitApp = document.getElementById('exit-app');
  elements.themeLight = document.getElementById('theme-light');
  elements.themeDark = document.getElementById('theme-dark');
  elements.themeSystem = document.getElementById('theme-system');
  elements.aboutApp = document.getElementById('about-app');

  // Radio buttons
  elements.mathType = document.getElementsByName('math-type');
  elements.outputMode = document.getElementsByName('output-mode');
}

// Load configuration from jxl_config.json5
function loadConfig() {
  console.log('[VERBOSE] loadConfig(): config file path =', configFile);
  console.log('[VERBOSE] loadConfig(): config file exists =', fs.existsSync(configFile));

  if (fs.existsSync(configFile)) {
    try {
      // Use JSON5.parse instead of JSON.parse
      let savedConfig = JSON5.parse(fs.readFileSync(configFile, 'utf8'));
      console.log('[VERBOSE] loadConfig(): successfully parsed config file');
      console.log('[VERBOSE] loadConfig(): saved config version =', savedConfig.version);
      console.log('[VERBOSE] loadConfig(): current app version =', appVersion);

      // VERSION CHECK: If saved version is different from current app version
      if (savedConfig.version !== appVersion) {
        console.log("[VERBOSE] Version mismatch detected. Resetting binary path to default.");
        // Reset the path to the new default location
        savedConfig.cjxlPath = defaultConfig.cjxlPath;
        // Update the version in the config so it doesn't reset every time
        savedConfig.version = appVersion;

        // Save the corrected config immediately
        fs.writeFileSync(configFile, JSON5.stringify(savedConfig, null, 2));
        console.log('[VERBOSE] loadConfig(): saved updated config file');
      }

      config = { ...defaultConfig, ...savedConfig };
      console.log('[VERBOSE] loadConfig(): config loaded successfully');
      console.log('[VERBOSE] loadConfig(): final config cjxlPath =', config.cjxlPath);
    } catch (e) {
      console.error('[VERBOSE] Error loading JSON5 config:', e);
      console.log('[VERBOSE] loadConfig(): will backup corrupted config and create new one');

      // Backup the corrupted file
      try {
        const backupPath = configFile + '.backup';
        fs.copyFileSync(configFile, backupPath);
        console.log('[VERBOSE] loadConfig(): backed up corrupted config to', backupPath);
      } catch (backupError) {
        console.warn('[VERBOSE] loadConfig(): failed to backup corrupted config:', backupError);
      }

      config = { ...defaultConfig };
      console.log('[VERBOSE] loadConfig(): using default config due to error');
      saveConfig(); // Create a fresh config file
    }
  } else {
    config = { ...defaultConfig };
    console.log('[VERBOSE] loadConfig(): config file not found, using defaults and creating initial file');
    saveConfig(); // Create the initial commented file
  }
}

// Check if cjxl.exe exists at start
function checkBinary() {
  if (!fs.existsSync(config.cjxlPath)) {
    const toast = document.getElementById('binary-toast');
    const toastMessage = toast.querySelector('.toast-message');

    // Update the popup content with the path and instructions
    toastMessage.innerHTML = `
      <div style="margin-bottom: 10px; font-family: 'JetBrains Mono', monospace; font-size: 0.85rem; word-break: break-all; opacity: 0.9;">
        Attempted path: <br>${config.cjxlPath}
      </div>
      <div style="font-weight: 500; margin-top: 8px;">
        To fix this, please:
        <ul style="margin: 8px 0 0 15px; padding: 0; font-size: 0.85rem; line-height: 1.4;">
          <li>Go to <b>File > Select cjxl.exe Path...</b></li>
          <li>Or delete <b>jxl_config.json</b> in your AppData folder to reset.</li>
        </ul>
      </div>
    `;

    toast.style.display = 'flex';
    // Removed: logMessage for missing binary to keep the log clean for conversion info
  }
}

// Global function to close the toast
window.closeToast = function() {
  const toast = document.getElementById('binary-toast');
  toast.style.opacity = '0';
  setTimeout(() => { toast.style.display = 'none'; }, 300);
};

// Save configuration to jxl_config.json5
function saveConfig() {
  const commentedOutput = `{
  // Creepio's JXL Batch Convert Config
  // Schema for VS Code validation
  "$schema": "./jxl_config_schema.json",

  "version": "${config.version}",

  // cjxl.exe location
  "cjxlPath": ${JSON5.stringify(config.cjxlPath)},

  // JXL distance (0 = Lossless, 1.0 = High Quality, 1.5 = Balanced)
  "jxl_distance": "${config.jxl_distance}",

  // JXL effort level (1-9, higher = better compression but slower)
  "jxl_effort": ${config.jxl_effort},

  // Maximum parallel conversion jobs
  "jxl_max_parallel_jobs": ${config.jxl_max_parallel_jobs},

  // Force VarDCT mode even for lossless
  "jxl_force_vardct": ${config.jxl_force_vardct},

  // Enable progressive rendering
  "jxl_enable_progressive": ${config.jxl_enable_progressive},

  // Add photon noise synthesis
  "jxl_add_noise": ${config.jxl_add_noise},

  // ISO value for noise synthesis
  "jxl_noise_iso": "${config.jxl_noise_iso}",

  // Append settings info to filename
  "appendNamesWithInfo": ${config.appendNamesWithInfo},

  // Auto-determine output path
  "autoSetPath": ${config.autoSetPath},

  // Fallback to JPEG if JXL is larger than input
  "jxl_jpeg_fallback": ${config.jxl_jpeg_fallback},

  // Action when output file exists
  "fileExistsAction": "${config.fileExistsAction}",

  // Output mode (original/specific/subfolder)
  "outputMode": "${config.outputMode}",

  // Specific output directory path
  "specificPath": ${JSON5.stringify(config.specificPath)},

  // Subfolder name for output
  "subfolderName": ${JSON5.stringify(config.subfolderName)},

  // UI theme
  "theme": "${config.theme}",

  // Window position and size
  "winX": ${config.winX || 100},
  "winY": ${config.winY || 100},
  "winWidth": ${config.winWidth || 1024},
  "winHeight": ${config.winHeight || 768}
}`;

  try {
    fs.writeFileSync(configFile, commentedOutput);
  } catch (e) {
    console.error('Error saving config:', e);
  }
}

// Setup event listeners
function setupEventListeners() {
  // File management buttons
  elements.btnAddFiles.addEventListener('click', addFiles);
  elements.btnRemove.addEventListener('click', removeFile);
  elements.btnClear.addEventListener('click', clearFiles);

  // Preset selection
  elements.presetSelect.addEventListener('change', onPresetChange);

  // Conversion buttons
  elements.startConversion.addEventListener('click', startConversion);

  // Log
  elements.clearLog.addEventListener('click', clearLog);

  // Menu dropdown toggle functionality
  setupMenuToggles();

  // Menu items
  elements.selectCjxl.addEventListener('click', selectCjxlPath);
  elements.openConfigFile.addEventListener('click', openConfigFileWithEditor);
  elements.clearCjxlPath.addEventListener('click', clearCjxlPath);
  elements.openUserData.addEventListener('click', openUserDataFolder);
  elements.resetSettings.addEventListener('click', resetSettings);
  elements.exitApp.addEventListener('click', exitApp);
  elements.themeLight.addEventListener('click', () => setTheme('Light'));
  elements.themeDark.addEventListener('click', () => setTheme('Dark'));
  elements.themeSystem.addEventListener('click', () => setTheme('System'));
  elements.aboutApp.addEventListener('click', showAbout);

  // Browse directory (custom modal)
  elements.browseDir.addEventListener('click', showFolderModal);
  elements.setSelected.addEventListener('click', setToSelected);

  // Modal buttons
  document.getElementById('modal-confirm').addEventListener('click', () => {
    elements.specificPath.value = currentModalPath;
    document.getElementById('folder-modal').style.display = 'none';
    saveConfig();
  });

  document.getElementById('modal-cancel').addEventListener('click', () => {
    document.getElementById('folder-modal').style.display = 'none';
  });

  // File list selection change - removed since we now use click events on individual rows

  // Subfolder name change
  elements.subfolderName.addEventListener('input', updateSubfolderPath);

  // Toggle button event listeners
  document.querySelectorAll('.toggle-button').forEach(button => {
    button.addEventListener('click', function() {
      const group = this.dataset.group;
      const value = this.dataset.value;

      // Remove active class from all buttons in this group
      document.querySelectorAll(`.toggle-button[data-group="${group}"]`).forEach(btn => {
        btn.classList.remove('active');
      });

      // Add active class to clicked button
      this.classList.add('active');

      // Update dependent controls
      if (group === 'output-mode') {
        updateOutputControls();
      } else if (group === 'math-type') {
        updateNoiseControls();
        updateFallbackState();
      }

      // Save configuration
      syncConfigFromUI();
      saveConfig();
    });
  });

  // Input changes that should save config
  const configInputs = [
    elements.distance, elements.effort, elements.maxJobs,
    elements.forceVardct, elements.progressive, elements.noise,
    elements.noiseIso, elements.fallback, elements.appendNames,
    elements.autoDetermine, elements.fileExists, elements.subfolderName
  ];

  configInputs.forEach(input => {
    if (input.type === 'checkbox') {
      input.addEventListener('change', () => {
        syncConfigFromUI();
        saveConfig();
      });
    } else {
      input.addEventListener('input', () => {
        syncConfigFromUI();
        saveConfig();
      });
    }
  });

  // Add dependency listener for fallback checkbox
  document.getElementById('force-vardct').addEventListener('change', () => {
    updateFallbackState();
    saveConfig(); // Ensure the state is saved
  });

  // Add dependency listener for noise ISO input
  document.getElementById('noise').addEventListener('change', () => {
    const noiseCheckbox = document.getElementById('noise');
    const noiseIsoInput = document.getElementById('noise-iso');
    noiseIsoInput.disabled = !noiseCheckbox.checked;
    if (!noiseCheckbox.checked) {
      noiseIsoInput.value = "10"; // Reset to default
    }
    saveConfig();
  });

  // Radio buttons
  elements.mathType.forEach(radio => radio.addEventListener('change', saveConfig));
  elements.outputMode.forEach(radio => radio.addEventListener('change', () => {
    updateOutputControls();
    saveConfig();
  }));

  // Window resize and move
  window.addEventListener('resize', saveWindowBounds);
  nw.Window.get().on('move', saveWindowBounds);
}

// Set theme
function setTheme(themeName) {
  config.theme = themeName;
  saveConfig();

  const body = document.body;

  // Determine actual theme if "System" is selected
  let activeTheme = themeName;
  if (themeName === 'System') {
    activeTheme = window.matchMedia('(prefers-color-scheme: light)').matches ? 'Light' : 'Dark';
  }

  // Set the global attribute
  body.setAttribute('data-theme', activeTheme.toLowerCase());

  updateThemeMenuUI(themeName);
}

// Theme menu UI update function
function updateThemeMenuUI(theme) {
  // This is a simplified implementation
  // In a real app, you'd add checkmarks to the menu items
  console.log('Theme set to:', theme);
}

// Update theme menu checkmarks
function updateThemeMenuCheckmarks(theme) {
  // This is a simplified implementation
  // In a real app, you'd add checkmarks to the menu items
  console.log('Theme set to:', theme);
}

// Restore UI state from config
function restoreUIState() {
  elements.presetSelect.value = getPresetValue(config.selectedPreset);
  elements.distance.value = config.jxl_distance;
  elements.effort.value = config.jxl_effort;
  elements.maxJobs.value = config.jxl_max_parallel_jobs;
  elements.forceVardct.checked = config.jxl_force_vardct;
  elements.progressive.checked = config.jxl_enable_progressive;
  elements.noise.checked = config.jxl_add_noise;
  elements.noiseIso.value = config.jxl_noise_iso;
  elements.fallback.checked = config.jxl_jpeg_fallback;
  elements.appendNames.checked = config.appendNamesWithInfo;
  elements.autoDetermine.checked = config.autoSetPath;
  elements.fileExists.value = config.fileExistsAction.toLowerCase().replace(' ', '-');
  elements.subfolderName.value = config.subfolderName;
  elements.specificPath.value = config.specificPath;

  // Set toggle buttons
  setToggleValue('math-type', config.selectedPreset.includes('VarDCT') ? 'vardct' : 'modular');
  setToggleValue('output-mode', config.outputMode.toLowerCase());

  // Update controls
  updateNoiseControls();
  updateFallbackState();

  // Ensure fallback checkbox is properly set based on config
  elements.fallback.checked = config.jxl_jpeg_fallback && !elements.fallback.disabled;
}

// Helper function to set toggle button value
function setToggleValue(name, value) {
  const buttons = document.querySelectorAll(`.toggle-button[data-value][data-group="${name}"]`);
  buttons.forEach(button => {
    if (button.dataset.value === value) {
      button.classList.add('active');
    } else {
      button.classList.remove('active');
    }
  });
}

// Helper function to get toggle button value
function getToggleValue(name) {
  const activeButton = document.querySelector(`.toggle-button.active[data-group="${name}"]`);
  return activeButton ? activeButton.dataset.value : null;
}

// Get preset value for select element
function getPresetValue(presetName) {
  const mapping = {
    "Default (VarDCT D1.0)": "default",
    "Middle Road (VarDCT D1.5)": "middle",
    "Screenshot (Modular D0)": "screenshot",
    "Lossless (Modular D0)": "lossless",
    "Near Lossless (Modular D0.1)": "near-lossless"
  };
  return mapping[presetName] || "middle";
}

// Update noise ISO control enabled state
function updateNoiseControls() {
  elements.noiseIso.disabled = !elements.noise.checked;
}

// Update fallback checkbox enabled state
// Function to handle the dependency logic for fallback checkbox
function updateFallbackState() {
  const mathType = getToggleValue('math-type');
  const forceVarDCT = document.getElementById('force-vardct');
  const fallbackLossless = document.getElementById('fallback');

  // Fallback only makes sense for VarDCT mode
  if (mathType === 'modular' || !forceVarDCT.checked) {
    fallbackLossless.checked = false;
    fallbackLossless.disabled = true;
    fallbackLossless.parentElement.style.opacity = "0.5";
  } else {
    fallbackLossless.disabled = false;
    fallbackLossless.parentElement.style.opacity = "1.0";
  }
}

// Update output controls visibility
function updateOutputControls() {
  const outputMode = getToggleValue('output-mode');

  document.getElementById('specific-dir-group').style.display = outputMode === 'specific' ? 'block' : 'none';
  document.getElementById('subfolder-group').style.display = outputMode === 'subfolder' ? 'block' : 'none';

  elements.specificPath.disabled = !elements.autoDetermine.checked;
  elements.browseDir.disabled = !elements.autoDetermine.checked;
  // Enable "set to selected" button when a file is selected in the file list
  elements.setSelected.disabled = elements.selectedIndex === -1;
}

// Sync config object with current UI values
function syncConfigFromUI() {
  config.jxl_distance = elements.distance.value;
  config.jxl_effort = parseInt(elements.effort.value);
  config.jxl_max_parallel_jobs = parseInt(elements.maxJobs.value);
  config.jxl_force_vardct = elements.forceVardct.checked;
  config.jxl_enable_progressive = elements.progressive.checked;
  config.jxl_add_noise = elements.noise.checked;
  config.jxl_noise_iso = elements.noiseIso.value;
  config.jxl_jpeg_fallback = elements.fallback.checked;
  config.appendNamesWithInfo = elements.appendNames.checked;
  config.autoSetPath = elements.autoDetermine.checked;
  config.fileExistsAction = elements.fileExists.value;
  config.subfolderName = elements.subfolderName.value;
  config.specificPath = elements.specificPath.value;

  // Update toggle button values
  const mathType = getToggleValue('math-type');
  const outputMode = getToggleValue('output-mode');

  // Update selectedPreset based on current settings
  if (mathType === 'modular') {
    if (config.jxl_distance === "0") {
      config.selectedPreset = "Lossless (Modular D0)";
    } else if (config.jxl_distance === "0.1") {
      config.selectedPreset = "Near Lossless (Modular D0.1)";
    } else {
      config.selectedPreset = "Screenshot (Modular D0)"; // fallback
    }
  } else { // vardct
    if (config.jxl_distance === "1.0" && config.jxl_effort === 7) {
      config.selectedPreset = "Default (VarDCT D1.0)";
    } else if (config.jxl_distance === "1.5" && config.jxl_effort === 5) {
      config.selectedPreset = "Middle Road (VarDCT D1.5)";
    } else {
      config.selectedPreset = "Middle Road (VarDCT D1.5)"; // fallback
    }
  }

  config.outputMode = outputMode;
}

// Update subfolder path display
function updateSubfolderPath() {
  if (droppedFiles.length > 0) {
    const firstFileDir = path.dirname(droppedFiles[0]);
    elements.subfolderPath.textContent = path.join(firstFileDir, elements.subfolderName.value);
  } else {
    // Show placeholder path when no files are loaded
    elements.subfolderPath.textContent = `(first input folder)\\${elements.subfolderName.value}`;
  }
  syncConfigFromUI();
  saveConfig();
}

// Save window bounds (simplified for NW.js)
function saveWindowBounds() {
  const win = nw.Window.get();
  config.winWidth = win.width;
  config.winHeight = win.height;
  config.winX = win.x;
  config.winY = win.y;
  saveConfig();
}

// Preset change handler
function onPresetChange() {
  const preset = elements.presetSelect.value;

  // Reset checkboxes
  elements.forceVardct.checked = true;
  elements.progressive.checked = false;
  elements.noise.checked = false;
  elements.noiseIso.value = "10";

  // Set values based on preset
  switch (preset) {
    case 'default':
      setToggleValue('math-type', 'vardct');
      elements.distance.value = "1.0";
      elements.effort.value = 7;
      elements.noise.disabled = false; // Enable noise for VarDCT presets
      break;
    case 'middle':
      setToggleValue('math-type', 'vardct');
      elements.distance.value = "1.5";
      elements.effort.value = 5;
      elements.noise.disabled = false; // Enable noise for VarDCT presets
      break;
    case 'screenshot':
      setToggleValue('math-type', 'modular');
      elements.distance.value = "0";
      elements.effort.value = 7;
      elements.noise.disabled = true; // Disable noise for lossless screenshot preset
      break;
    case 'lossless':
      setToggleValue('math-type', 'modular');
      elements.distance.value = "0";
      elements.effort.value = 7;
      elements.noise.disabled = true; // Disable noise for lossless
      break;
    case 'near-lossless':
      setToggleValue('math-type', 'modular');
      elements.distance.value = "0.1";
      elements.effort.value = 7;
      elements.noise.disabled = true; // Disable noise for near-lossless
      break;
  }

  updateFallbackState();
  syncConfigFromUI();
  saveConfig();
}

// File management functions
function addFiles() {
  const input = document.createElement('input');
  input.type = 'file';
  input.multiple = true;
  input.accept = '.jpg,.jpeg,.png,.tif,.tiff,.bmp';

  input.onchange = (e) => {
    const files = Array.from(e.target.files);
    const wasEmpty = droppedFiles.length === 0;

    files.forEach(file => {
      if (!droppedFiles.includes(file.path)) {
        droppedFiles.push(file.path);
      }
    });

    // Auto-determine path if enabled and this is the first file(s)
    if (elements.autoDetermine.checked && wasEmpty && droppedFiles.length > 0) {
      const firstFileDir = path.dirname(droppedFiles[0]);
      elements.specificPath.value = path.join(firstFileDir, 'jxl_output');

      // Switch to specific directory mode if currently in original folder mode
      if (getToggleValue('output-mode') === 'original') {
        setToggleValue('output-mode', 'specific');
        updateOutputControls();
      }
    }

    updateFileList();
  };

  input.click();
}

function removeFile() {
  const selectedIndex = elements.selectedIndex;
  if (selectedIndex >= 0) {
    const selectedFile = droppedFiles[selectedIndex];
    if (confirm(`Remove '${path.basename(selectedFile)}' from the list?`)) {
      droppedFiles.splice(selectedIndex, 1);
      elements.selectedIndex = -1; // Reset selection
      updateFileList();
    }
  }
}

function clearFiles() {
  if (droppedFiles.length > 0) {
    if (confirm(`Clear the entire file list (${droppedFiles.length} files)?`)) {
      droppedFiles = [];
      updateFileList();
    }
  }
}

function formatBytes(bytes) {
  if (bytes === 0) return '0 B';
  const k = 1024, sizes = ['B', 'KB', 'MB', 'GB'];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return parseFloat((bytes / Math.pow(k, i)).toFixed(1)) + ' ' + sizes[i];
}

function updateFileList() {
  const container = document.getElementById('file-list-rows');
  container.innerHTML = '';

  droppedFiles.forEach((filePath, index) => {
    const stats = fs.statSync(filePath);
    const ext = path.extname(filePath).toUpperCase().replace('.', '');
    const name = path.basename(filePath);
    const parent = path.dirname(filePath);

    const row = document.createElement('div');
    row.className = 'file-row';
    row.innerHTML = `
      <div class="col-name">${name}</div>
      <div class="col-ext">${ext}</div>
      <div class="col-size">${formatBytes(stats.size)}</div>
      <div class="col-path" title="${parent}">${parent}</div>
    `;

    row.onclick = () => {
        // Simple selection logic
        document.querySelectorAll('.file-row').forEach(r => r.classList.remove('selected'));
        row.classList.add('selected');
        elements.selectedIndex = index; // Store index for removal
        updateOutputControls();
    };

    container.appendChild(row);
  });

  elements.fileCount.textContent = `Files to Convert: (${droppedFiles.length})`;
  const btnText = elements.startConversion.querySelector('.btn-content');
  if (btnText) {
    btnText.textContent = `START CONVERSION (${droppedFiles.length} FILES)`;
  }
  elements.startConversion.disabled = droppedFiles.length === 0;
  updateSubfolderPath();
}

// Setup menu dropdown toggles
function setupMenuToggles() {
  const menuItems = document.querySelectorAll('.menu-bar > .menu-item');
  let isMenuOpen = false;

  menuItems.forEach(item => {
    item.addEventListener('click', (e) => {
      e.stopPropagation();
      isMenuOpen = !item.classList.contains('active');
      menuItems.forEach(i => i.classList.remove('active'));
      if (isMenuOpen) item.classList.add('active');
    });

    item.addEventListener('mouseenter', () => {
      if (isMenuOpen) {
        menuItems.forEach(i => i.classList.remove('active'));
        item.classList.add('active');
      }
    });
  });

  document.addEventListener('click', () => {
    isMenuOpen = false;
    menuItems.forEach(i => i.classList.remove('active'));
  });
}

// Custom folder picker modal functions
async function showFolderModal() {
  const modal = document.getElementById('folder-modal');
  const breadcrumb = document.getElementById('modal-breadcrumb');

  // Reset UI state before showing
  breadcrumb.textContent = "Browse for a folder";
  modal.style.display = 'flex';

  await listDrives();
}

async function listDrives() {
  const browser = document.getElementById('modal-browser');
  const breadcrumb = document.getElementById('modal-breadcrumb');
  browser.innerHTML = '';
  breadcrumb.textContent = "Browse for a folder";
  currentModalPath = '';

  // Use PowerShell to get drive letters and labels
  const { exec } = require('child_process');
  const psCommand = `powershell -NoProfile -Command "Get-CimInstance Win32_LogicalDisk | Select-Object DeviceID, VolumeName | ConvertTo-Json"`;

  exec(psCommand, (err, stdout) => {
    if (err) {
      console.error("Failed to list drives via PowerShell:", err);
      return;
    }

    try {
      let drives = JSON.parse(stdout);
      // Ensure drives is an array (JSON.parse returns a single object if only one drive exists)
      if (!Array.isArray(drives)) drives = [drives];

      drives.forEach(drive => {
        const letter = drive.DeviceID;
        const label = drive.VolumeName || 'Local Disk';

        const div = document.createElement('div');
        div.className = 'browser-item drive';
        div.innerHTML = `<span>💽</span> <strong>${letter}</strong> (${label})`;
        div.onclick = () => navigateTo(letter + '\\');
        browser.appendChild(div);
      });
    } catch (parseError) {
      console.error("Error parsing drive list:", parseError);
    }
  });
}

function navigateTo(targetPath) {
  currentModalPath = targetPath;
  document.getElementById('modal-breadcrumb').textContent = targetPath;
  const browser = document.getElementById('modal-browser');
  browser.innerHTML = '';

  const back = document.createElement('div');
  back.className = 'browser-item';
  back.innerHTML = `<span>⬅️</span> .. (Back to Drives)`;

  // If we are at C:\ or D:\, "Back" should go to the main drive list
  const isDriveRoot = /^[A-Z]:\\$/.test(targetPath);

  back.onclick = () => {
    if (isDriveRoot) {
      listDrives();
    } else {
      navigateTo(path.dirname(targetPath));
    }
  };

  browser.appendChild(back);

  fs.readdir(targetPath, { withFileTypes: true }, (err, files) => {
    if (err) {
      alert("Access Denied or Folder Error");
      return;
    }
    files.filter(f => f.isDirectory()).forEach(folder => {
      const div = document.createElement('div');
      div.className = 'browser-item folder';
      div.innerHTML = `<span>📁</span> ${folder.name}`;
      div.onclick = () => navigateTo(path.join(targetPath, folder.name));
      browser.appendChild(div);
    });
  });
}

// Setup drag and drop
function setupDragAndDrop() {
  // Use the file-list-wrapper div for drag and drop instead of the old select element
  const fileListWrapper = document.querySelector('.file-list-wrapper');
  if (fileListWrapper) {
    fileListWrapper.addEventListener('dragover', (e) => {
      e.preventDefault();
      e.dataTransfer.dropEffect = 'copy';
    });

    fileListWrapper.addEventListener('drop', (e) => {
    e.preventDefault();

    const files = Array.from(e.dataTransfer.files);
    const wasEmpty = droppedFiles.length === 0;

    files.forEach(file => {
      const ext = path.extname(file.name).toLowerCase();
      if (['.jpg', '.jpeg', '.png', '.tif', '.tiff', '.bmp'].includes(ext)) {
        if (!droppedFiles.includes(file.path)) {
          droppedFiles.push(file.path);
        }
      }
    });

    // Auto-determine path if enabled
    if (elements.autoDetermine.checked && wasEmpty && droppedFiles.length > 0) {
      const firstFileDir = path.dirname(droppedFiles[0]);
      elements.specificPath.value = path.join(firstFileDir, 'jxl_output');

      if (getToggleValue('output-mode') === 'original') {
        setToggleValue('output-mode', 'specific');
        updateOutputControls();
      }
    }

    updateFileList();
    });
  }
}

// Menu action handlers
function selectCjxlPath() {
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = '.exe';

  // Force it to start in the app's local bin folder
  const binPath = path.join(process.cwd(), 'bin');
  input.setAttribute('nwworkingdir', binPath);

  input.onchange = (e) => {
    if (e.target.files.length > 0) {
      const newPath = e.target.files[0].path;
      config.cjxlPath = newPath;
      saveConfig();
      alert(`cjxl.exe path updated to:\n${newPath}`);
      document.getElementById('binary-toast').style.display = 'none';
    }
  };
  input.click();
}

function openConfigFolder() {
  // This opens the directory where jxl_config.json actually lives
  const configDir = path.dirname(configFile);
  const { exec } = require('child_process');
  exec(`explorer "${configDir}"`);
}

function openUserDataFolder() {
  // nw.App.dataPath typically ends in \User Data\Default
  const userDataPath = path.dirname(nw.App.dataPath);
  nw.Shell.openItem(userDataPath);
}

// New function to open JSON with system editor
function openConfigFileWithEditor() {
  if (fs.existsSync(configFile)) {
    nw.Shell.openItem(configFile);
  }
}

// New function to clear cjxl path
function clearCjxlPath() {
  config.cjxlPath = '';
  saveConfig();
  alert('cjxl.exe path has been cleared.');
}

function updateStartButtonState() {
  const btn = elements.startConversion;
  const btnContent = btn.querySelector('.btn-content');
  const progressFill = btn.querySelector('.progress-fill');

  if (isConverting) {
    btn.disabled = false; // Keep enabled so user can click "Stop"
    btn.classList.add('converting');
    // progressFill is updated elsewhere, but ensure it exists
  } else {
    btn.disabled = droppedFiles.length === 0;
    btn.classList.remove('converting');
    progressFill.style.width = '0%'; // Reset bar
    btnContent.innerText = `START CONVERSION (${droppedFiles.length} FILES)`;
  }
}

function resetSettings() {
  if (confirm('Are you sure you want to reset all settings to their default values?')) {
    // Preserve window bounds
    const winBounds = {
      winX: config.winX,
      winY: config.winY,
      winWidth: config.winWidth,
      winHeight: config.winHeight
    };

    config = { ...defaultConfig, ...winBounds };
    localStorage.removeItem('jxl_config');
    restoreUIState();
    updateFileList();
    updateOutputControls();
  }
}

function exitApp() {
  if (confirm('Are you sure you want to exit the application?')) {
    nw.Window.get().close();
  }
}

function showAbout() {
  const aboutText = `Creepio's JXL Batch Convert v0.0.7

A powerful tool for batch converting images to JPEG XL format with advanced compression options and parallel processing.

Author: Neil V. Moore
Built with NW.js for cross-platform compatibility.

Features:
• Lossy and lossless JPEG XL compression
• Parallel processing for fast conversion
• Drag & drop file support
• Advanced encoding parameters
• Theme support (Light/Dark/System)
• Real-time conversion progress`;

  alert(aboutText);
}

function browseDirectory() {
  // Try NW.js native directory picker first
  try {
    const win = nw.Window.get();
    const input = document.createElement('input');
    input.type = 'file';
    input.webkitdirectory = true;

    input.onchange = function(e) {
      const files = e.target.files;
      if (files && files.length > 0) {
        // Use the path property which should contain the full directory path
        elements.specificPath.value = files[0].path;
        saveConfig();
      }
    };

    input.click();
  } catch (error) {
    console.error('Directory picker error:', error);
    alert('Directory selection is not supported in this environment.');
  }
}

function setToSelected() {
  const selectedIndex = elements.selectedIndex;
  if (selectedIndex >= 0) {
    const selectedFile = droppedFiles[selectedIndex];
    const dir = path.dirname(selectedFile);
    elements.specificPath.value = path.join(dir, 'jxl_output');
    saveConfig();
  } else {
    alert('Please select a file from the list first.');
  }
}

// Conversion functions
async function startConversion() {
  if (isConverting || droppedFiles.length === 0) return;

  isConverting = true;
  abortConversion = false;
  updateStartButtonState();

  try {
    if (!fs.existsSync(config.cjxlPath)) {
      alert(`cjxl.exe not found at ${config.cjxlPath}`);
      return;
    }

    const btn = elements.startConversion;
    const btnText = btn.querySelector('.btn-content');

    // Handle Text Swap locally to prevent interference
    const setBtnText = (txt) => { btnText.textContent = txt; };

    btn.onmouseenter = () => { if(isConverting) setBtnText("STOP CONVERSION (CANCEL)"); };
    btn.onmouseleave = () => { if(isConverting) setBtnText(`CONVERTING... ${lastPercent}%`); };

    let lastPercent = 0;
    elements.logOutput.innerHTML = '';
    logMessage(`--- SESSION START: ${new Date()} ---`, 'info');

    const totalFiles = droppedFiles.length;

    const jobs = [];
    let successCount = 0;
    let failCount = 0;
    let skipCount = 0;

    const sessionStart = Date.now();
    let totalInSize = 0;
    let totalOutSize = 0;

    // Process files
    for (let i = 0; i < totalFiles; i++) {
    if (abortConversion) break;

    lastPercent = Math.round((i / totalFiles) * 100);
    btn.style.setProperty('--progress', `${lastPercent}%`);

    if (!btn.matches(':hover')) {
      setBtnText(`CONVERTING... ${lastPercent}%`);
    }

    const filePath = droppedFiles[i];
    const file = path.parse(filePath);
    const outputMode = getToggleValue('output-mode');

    let outDir;
    switch (outputMode) {
      case 'original':
        outDir = file.dir;
        break;
      case 'specific':
        outDir = elements.specificPath.value;
        break;
      case 'subfolder':
        outDir = path.join(file.dir, elements.subfolderName.value);
        break;
    }

    // Create output directory if it doesn't exist
    if (!fs.existsSync(outDir)) {
      try {
        fs.mkdirSync(outDir, { recursive: true });
      } catch (error) {
        logMessage(`ERROR: Could not create directory: ${outDir}\n`);
        continue;
      }
    }

    let tag = '';
    if (elements.appendNames.checked) {
      tag = ` (d${elements.distance.value.replace('.', '-')} e${elements.effort.value}`;
      if (elements.progressive.checked) tag += ' prog';
      if (elements.noise.checked) tag += ` noise${elements.noiseIso.value}`;
      tag += ')';
    }

    const dest = path.join(outDir, file.name + tag + '.jxl');

    // Handle file existence
    const existsAction = elements.fileExists.value;
    let action = 'New File';

    if (fs.existsSync(dest)) {
      switch (existsAction) {
        case 'skip':
          logMessage(`[${i + 1}/${droppedFiles.length}] SKIP: ${file.base} (File already exists)`, 'yellow');
          skipCount++;
          continue;
        case 'overwrite':
          action = 'Existing File Overwritten';
          break;
        case 'rename-old':
          const oldPath = getUniquePath(path.join(outDir, file.name + '.old' + file.ext));
          try {
            fs.renameSync(dest, oldPath);
            action = `Existing File Renamed to ${path.basename(oldPath)}`;
          } catch (error) {
            logMessage(`ERROR: Could not rename existing file: ${dest}\n`);
            failCount++;
            continue;
          }
          break;
        case 'rename-new':
          const newDest = getUniquePath(dest);
          dest = newDest;
          action = `New File Renamed to ${path.basename(newDest)}`;
          break;
      }
    }

    // Execute conversion
    const result = await convertFile(filePath, dest, i + 1);
    if (result.success) {
      successCount++;
      const stats = fs.statSync(filePath);
      totalInSize += stats.size;
      if (fs.existsSync(dest)) {
        totalOutSize += fs.statSync(dest).size;
      }
    } else {
      failCount++;
    }
  }

  // Show summary
  const sessionDuration = ((Date.now() - sessionStart) / 1000).toFixed(2);
  const totalDiff = totalOutSize - totalInSize;
  const totalPct = totalInSize > 0 ? ((totalDiff / totalInSize) * 100).toFixed(2) : 0;

  logMessage(`\n--- CONVERSION SUMMARY ---`, 'info');
  if (abortConversion) {
    logMessage(`!!! PROCESS ABORTED BY USER !!!`, 'yellow');
  }
  logMessage(`Total Time:   ${sessionDuration} seconds`);
  logMessage(`Total Input:  ${formatSize(totalInSize)}`);
  logMessage(`Total Output: ${formatSize(totalOutSize)}`);

  // Color code the total change: green for savings, red for larger
  const totalChangeColor = totalDiff <= 0 ? 'success' : 'error';
  logMessage(`Total Change: <span class="log-${totalChangeColor}">${formatSize(Math.abs(totalDiff))} (${totalPct > 0 ? '+' : ''}${totalPct}%)</span>`);

  logMessage(`\nSuccessfully converted: <span class="log-success">${successCount} files</span>`);
  if (failCount > 0) logMessage(`Failed conversions:     <span class="log-error">${failCount} files</span>`);
  if (skipCount > 0) logMessage(`Skipped files:          <span class="log-yellow">${skipCount} files</span>`);

    // Determine final status text & animation
    let finalStatus = "FINISHED CONVERTING!";
    let flashClass = "success-flash";
    if (abortConversion) {
      finalStatus = "ABORTED BY USER!";
      flashClass = "error-flash";
    } else if (failCount > 0) {
      finalStatus = "FINISHED WITH ERRORS";
      flashClass = "error-flash";
    }

    // Finalize UI state for completion
    btn.classList.remove('shimmering', 'is-converting');
    btn.classList.add(flashClass);
    setBtnText(finalStatus);

    logMessage(`--- Batch Complete ---`, 'success');
  } catch (err) {
    logMessage(`Batch Error: ${err.message}`, 'error');
  } finally {
    // THIS IS THE KEY: Force the UI back to "Ready" state
    isConverting = false;
    updateStartButtonState();
    elements.statusText.innerText = "Ready";
  }
}

function stopConversion() {
  abortConversion = true;
  // Kill any running cjxl processes (simplified)
  try {
    execFile('taskkill', ['/f', '/im', 'cjxl.exe'], (error) => {
      if (error) console.error('Error killing processes:', error);
    });
  } catch (error) {
    console.error('Error stopping conversion:', error);
  }
}

function convertFile(filePath, outputPath, index) {
  return new Promise((resolve) => {
    const startTime = Date.now();

    // Arguments must be individual strings in an array - execFile handles spaces properly
    const args = [
      '-j', '0',
      '-d', config.jxl_distance,
      '--effort', config.jxl_effort,
      '--container=1',
      '--lossless_jpeg=0',
      filePath,
      outputPath
    ];

    execFile(config.cjxlPath, args, (error, stdout, stderr) => {
      const duration = ((Date.now() - startTime) / 1000).toFixed(2);

      if (error) {
        logMessage(`[${index}/${droppedFiles.length}] FAIL: ${path.basename(filePath)} (${duration}s)`, 'error');
        logMessage(`  Error: <span class="log-error">${error.message}</span>`);
        resolve({ success: false });
      } else {
        // Check if fallback is needed (only for JPEG files and when enabled in config)
        if (config.jxl_jpeg_fallback && path.extname(filePath).toLowerCase().match(/\.jpe?g/) && fs.existsSync(outputPath)) {
          const inStats = fs.statSync(filePath);
          const outStats = fs.statSync(outputPath);

          if (outStats.size > inStats.size) {
            // Fallback to lossless - remove the lossy output first
            fs.unlinkSync(outputPath);

            // Fallback arguments - NO manual quoting needed, execFile handles it
            const fallbackArgs = [
              '--lossless_jpeg=1',
              '--effort', config.jxl_effort,
              '--container=1',
              filePath,
              outputPath
            ];

            execFile(config.cjxlPath, fallbackArgs, (fallbackError) => {
              if (fallbackError) {
                logMessage(`[${index}/${droppedFiles.length}] FAIL: ${path.basename(filePath)} (${duration}s)`, 'error');
                logMessage(`  Fallback failed: <span class="log-error">${fallbackError.message}</span>`);
                resolve({ success: false });
              } else {
                // Detailed logging for fallback case
                const fallbackStats = fs.statSync(filePath);
                const fallbackOutStats = fs.statSync(outputPath);
                const fallbackInSize = fallbackStats.size;
                const fallbackOutSize = fallbackOutStats.size;
                const fallbackChangeBytes = fallbackOutSize - fallbackInSize;
                const fallbackChangePercent = ((fallbackChangeBytes / fallbackInSize) * 100).toFixed(2);

                const fallbackChangeColor = fallbackChangeBytes <= 0 ? 'success' : 'error';

                // Single log entry with all details and trailing blank line
                const fallbackLogEntry = `[${index}/${droppedFiles.length}] SUCCESS: ${path.basename(filePath)} (${duration}s)
  In:  <span class="log-gray">${filePath}</span>
  Out: <span class="log-gray">${outputPath}</span>
  Status: <span class="log-info">RETRY: Lossy was larger -> Switched to JPG Lossless Transcode</span>
  Sizes: In: ${formatSize(fallbackInSize)} | Out: ${formatSize(fallbackOutSize)}
  Change: <span class="log-${fallbackChangeColor}">${formatSize(Math.abs(fallbackChangeBytes))} (${fallbackChangePercent}%)</span>

`;
                logMessage(fallbackLogEntry, 'success');

                resolve({ success: true });
              }
            });
            return;
          }
        }

        // Detailed logging with metadata
        const stats = fs.statSync(filePath);
        const outStats = fs.statSync(outputPath);
        const inSize = stats.size;
        const outSize = outStats.size;
        const changeBytes = outSize - inSize;
        const changePercent = ((changeBytes / inSize) * 100).toFixed(2);

        // Color code the change line: green for savings, red for larger
        const changeColor = changeBytes <= 0 ? 'success' : 'error';

        // Single log entry with all details and trailing blank line
        const logEntry = `[${index}/${droppedFiles.length}] SUCCESS: ${path.basename(filePath)} (${duration}s)
  In:  <span class="log-gray">${filePath}</span>
  Out: <span class="log-gray">${outputPath}</span>
  Status: <span class="log-info">New File</span>
  Sizes: In: ${formatSize(inSize)} | Out: ${formatSize(outSize)}
  Change: <span class="log-${changeColor}">${formatSize(Math.abs(changeBytes))} (${changePercent}%)</span>

`;
        logMessage(logEntry, 'success');

        resolve({ success: true });
      }
    });
  });
}

function logMessage(message, type = '') {
  const div = document.createElement('div');
  if (type) div.className = `log-${type}`;
  div.innerHTML = message; // Use innerHTML to support color spans
  elements.logOutput.appendChild(div);
  elements.logOutput.scrollTop = elements.logOutput.scrollHeight;
}

function clearLog() {
  if (elements.logOutput.children.length > 0) {
    if (confirm('Clear the entire log?')) {
      elements.logOutput.innerHTML = '';
    }
  }
}

function getUniquePath(filePath) {
  const parsed = path.parse(filePath);
  let counter = 1;
  let newPath = path.join(parsed.dir, `${parsed.name} (${counter})${parsed.ext}`);

  while (fs.existsSync(newPath)) {
    counter++;
    newPath = path.join(parsed.dir, `${parsed.name} (${counter})${parsed.ext}`);
  }

  return newPath;
}

function formatSize(bytes) {
  if (bytes >= 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  } else if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  } else if (bytes >= 1024) {
    return `${(bytes / 1024).toFixed(2)} KB`;
  } else {
    return `${bytes} bytes`;
  }
}

// Initialize when DOM is loaded
document.addEventListener('DOMContentLoaded', init);
