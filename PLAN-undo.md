### Task: Undo for delete + probe-token echo wipe (branch `feat/undo-delete`)

- [x] `erase_on_ready` only fires for the `RiftReady` mark carrying the probe's token
  (`src/term/core.rs`, `shell_integration::ready_token`, `Probe::token`); test
  `only_the_probes_ready_mark_wipes_its_echo`
- [x] `order::remove` / `order::put_back` (entry at old index with all settings, folder content
  back unless moved since); replaces `sidebar::delete_folder`; tests in `order.rs`
- [x] Sidebar delete: toast "Deleted ..." with Undo per delete (`DeleteToast`, `id1`), confirm
  dialog unchanged
- [x] Secrets of a deleted connection deferred until the toast closes without Undo, the sidebar is
  released or the app quits (`PendingSecrets`); key cache dropped at once; crash ceiling as
  `ponytail:` comment
- [x] Locales `sidebar.deleted` (en, de), README features and status
- [ ] Manual (Jonas): delete a connection with a saved password, Undo, connect without being asked
  for the password; same place, icon, color tag, folder
- [ ] Manual (Jonas): delete a folder with subfolders and connections, Undo: folder back in place,
  content back inside
- [ ] Manual (Jonas): delete a connection with a saved password, let the toast expire, check in
  Windows Credential Manager (`Rift/Password/<id>`) that the entry is gone; same when quitting Rift
  while the toast is up
- [ ] Manual (Jonas): delete, switch profile, Undo does nothing (and the secret is gone after the
  toast)
- [ ] Manual (Jonas): shell integration over SSH still wipes the probe echo (bash), and
  `printf '\033]633;P;RiftReady=x,5.2,,\007'` typed while the probe is pending wipes nothing
- [ ] Later: Undo for identities, profiles, macros, highlight rules, custom widgets, local shells
  (same toast pattern; identities and profiles need the same deferred secret delete)
