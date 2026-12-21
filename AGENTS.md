# Agent instructions

These rules apply to all agents working in this repository and its subdirectories.

## Architecture: SRP, SoC, and IPC

- Prioritize the Single Responsibility Principle (SRP): each module, service, function, and Svelte component should have one focused purpose.
- Prioritize Separation of Concerns (SoC): keep presentation, UI state, validation, settings persistence, filesystem work, conversion scheduling, and encoder process management in separate modules.
- Create small, cohesive files instead of growing a single massive application file. Split files when they accumulate unrelated responsibilities; avoid arbitrary line limits or unnecessary abstraction.
- Keep privileged operations in the Tauri Rust backend. The Svelte renderer must not import Node.js filesystem/process APIs or Electron APIs directly.
- Use explicit, typed Tauri commands and events. Never expose generic dispatch, arbitrary shell execution, or unrestricted filesystem operations to the renderer. The preserved Electron version must retain its sandboxed, context-isolated preload bridge.
- Define shared IPC request, response, and event types. Validate incoming payloads and the sender in the backend, and return controlled errors.
- IPC event subscriptions must return cleanup functions. UI components must unsubscribe when destroyed.
- Keep conversion and path logic independent of the desktop framework so it can be tested through terminal commands without launching or controlling a GUI.
- Derive the displayed program version from package metadata through the backend; do not hardcode a separate version in the titlebar.

## Tooltips

- Prefer the shared NoLag tooltip components and actions for explanatory hover and focus help. Do not use HTML `title` attributes for tooltips; retain accessible names and keyboard access.

## No screen control or device access

- Do not take control of the user's screen, desktop, mouse, keyboard, browser, or application windows. Do not use computer-use tools, remote desktop tools, UI automation, simulated input, or equivalent mechanisms.
- Do not take, request, or capture screenshots, screen recordings, desktop streams, window captures, or other captures of the user's screen. You may inspect screenshots explicitly attached by the user; this does not permit inspecting other screen captures or accessing the user's screen.
- Do not access, activate, view, listen to, record, or stream from the user's webcam, camera, microphone, or other audio/video capture devices.
- Do not read the user's clipboard, monitor keystrokes, inspect unrelated open windows or tabs, or use other mechanisms to observe the user's activity.
- Do not bypass these restrictions through shell commands, scripts, libraries, browser automation, helper applications, remote debugging, or delegated agents.
- A general request to run, test, debug, or inspect the project does not grant permission for any of the prohibited actions. Do not ask the user to relax these rules as a routine testing step.

## Permitted development and verification

- Use repository files, source inspection, terminal commands, syntax checks, automated tests, and project-specific logs or program output for development and verification.
- Do not launch an interactive GUI unless the user explicitly asks you to launch it. An explicit launch request permits launching only; it does not permit observing or controlling the GUI.
- When visual or interactive verification is needed, describe the steps for the user to perform manually and ask for a written description of the result. You may inspect screenshots the user has explicitly attached. Do not request screenshots, recordings, or device access.
- If verification cannot be completed within these boundaries, report that limitation clearly and continue any permitted work.
