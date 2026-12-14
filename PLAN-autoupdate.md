## Task: relaunch after update and automatic updates (merge into PLAN.md)

- [x] Installer relaunches Rift after an in-app update (`/RELAUNCH=1`, non-elevated); interactive install keeps the checkbox. Tested locally with a test AppId and a dummy exe in a temp dir (silent install, relaunch entry ran, uninstalled, cleaned up).
- [x] Setting "Install updates automatically" (default on, only with the update check on).
- [x] Background download + verify into `%LOCALAPPDATA%\Rift\updates`, reuse of a stored valid installer, tampered file deleted.
- [x] Toasts "Update to x.y.z is ready" / "Version x.y.z is available" (once per version and run), replacing the update banner.
- [x] Install on quit (silent, no relaunch); "Restart now" with close confirmation (relaunch).
- [x] Re-verify through a read-only-shared handle right before running the installer.
- [x] Unit tests: plan on/off/check-off, cached reuse, tampered cache rejected, locked file can not be swapped, prefs parsing.
- [ ] Jonas: real update from release N to N+1 with auto-install on (toast, Restart now, Rift comes back) and once by just closing Rift (installs, no restart). Also once with auto-install off (toast with Install).
- [ ] Jonas: audit-tour shots `05_update_toast` and `05_update_ready_toast` (replace the old `05_update_banner_and_toast`).
