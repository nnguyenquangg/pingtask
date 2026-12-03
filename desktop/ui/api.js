// Calls a command of the desktop shell (Tauri IPC). Rejects with the error text.
window.api = (cmd, args = {}) => window.__TAURI__.core.invoke(cmd, args);
