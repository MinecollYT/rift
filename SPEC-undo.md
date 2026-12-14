## Undo for delete (sidebar)

- Deleting a connection or folder in the sidebar keeps the confirm dialog as before. After the
  delete is saved, a toast "Deleted "<name>"" with an Undo button appears (one toast per delete,
  autohide 5 s like the move toast; hover/focus pauses it).
- Undo puts the entry back at its old index in `Profile::connections` / `Profile::folders` (clamped
  if the list got shorter), unchanged: every setting, icon, color tag, parent folder. A folder takes
  back the subfolders and connections that moved up out of it, unless the user moved them elsewhere
  since. Undo only works in the profile the delete happened in, in a writable profile, and not if
  an entry with that id exists again. Logic: `order::remove` / `order::put_back`.
- Folder delete is unchanged: its content moves up one level, no connection is deleted.
- Secrets: the connection's own secrets (password, passphrase, imported key) stay in Credential
  Manager while the toast is up; only the connection id is kept in memory (`PendingSecrets` in
  `ui::sidebar`), never a secret value. They are deleted when the toast closes without Undo
  (timeout, close button), when the sidebar goes away (window closed) or when the app quits. The
  decrypted key cache (`ssh::key_cache`) is dropped right away; Undo reads from Credential
  Manager again.
- Known ceiling (`ponytail:` in `ui::sidebar`): a crash or kill while a delete toast is up leaves
  that connection's secrets in Credential Manager without an owner; `--purge-secrets`
  (uninstaller) removes them.
- known_hosts is not touched by a delete (shared with OpenSSH), so nothing to restore there.
  Jump host references to a deleted connection stay as they are (shown as broken) and work again
  after Undo.
- Not covered (no undo yet, confirm dialog only): identities (with secrets), profiles (file plus
  secrets), macros, highlight rules, custom widgets, local shell entries, port forwards, remote
  files.

## Shell integration: echo wipe bound to the probe token

- `TermCore::arm_erase` takes the probe's token along with the echo length. Only a `RiftReady`
  report whose token (first field) matches wipes the echoed probe line; a `RiftReady` printed by
  the server or by `cat` of a file wipes nothing and leaves the wipe armed until the real report
  or the probe's deadline. Token check: `shell_integration::ready_token`.
