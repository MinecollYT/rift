## Sidebar order: drag and drop, manual order

Status: built 2026-12-14 (feat/sidebar-dnd). Code: `src/order.rs` (model operations, no UI),
`src/ui/sidebar.rs` (drag, drop indicator, menus, dialog, toast).

### Model
- Manual order is the order of `Profile::folders` and `Profile::connections`. Siblings (same parent
  folder) are shown in the order they appear in their list. No order field: TOML arrays keep their
  order, so profile files, export/import (`share.rs`), `renew_ids` and app imports carry it as is.
- `Profile::sort`: `name` (default, not written) or `manual` (`sort = "manual"` at the top of the
  profile file; added to the share key list). No version bump: profiles without the field load as
  `name` and look exactly as before; their list order is kept untouched.
- Folders always come before connections in a folder, in both modes.
- Operations (`order::move_item`): `Before(sibling)` / `After(sibling)` (same kind only, takes the
  sibling's parent), `Into(folder)` (last in that folder, `None` = top level). A folder never goes
  into itself or below itself (`MoveError::IntoItself`). Hand-edited dangling parents count as top
  level, like the tree shows them.

### Sort mode decision
- Reordering (drop above/below, Alt+Up/Down) while sorted by name switches the profile to manual
  order, starting from the name order on screen (so only the moved entry changes place). The toast
  says so and offers Undo, which also restores "sort by name".
- Moving into a folder does not switch modes (in name order it lands at its alphabetical place).
- Right-click on the empty list area: "Order" with "Sort by name" / "Manual order" (checked items).
  Switching there never rewrites the stored order: back to manual shows the last manual order.

### Drag and drop
- Drag any row (folder or connection). Ghost: the entry's name in a small popover pill next to the
  cursor.
- Connection over a connection: insertion line above (upper half) or below (lower half), indented
  to the row's depth. Over a folder row: the folder gets an accent border and tint, drop = into it.
- Folder over a folder: top quarter = above, bottom quarter = below (collapsed folders only; below
  an open folder its content follows), middle = into. Over its own subtree or over connection rows:
  not allowed (not-allowed cursor, no indicator).
- Below the last row: the whole list gets an accent outline, drop = top level, at the end.
- A collapsed folder opens after the drag rests on it for 600 ms.
- Within 32 px of the list's top or bottom edge the list scrolls (8 px per 16 ms frame).
- The drop target is recomputed at the release point, so a list that scrolled since the last mouse
  move drops where the cursor is.
- Colors: accent raised to 3:1 against the window (`style::with_contrast`), like other non-text UI.
- No drag while a search is typed (the list shows matches only, so neighbours are not what is
  stored) and on read-only profiles. Multi-selection does not exist in the sidebar, so one entry
  moves at a time.

### Keyboard and menus
- `Action::SidebarMoveUp` / `SidebarMoveDown`: Alt+Up / Alt+Down in every preset, bound only in the
  `ConnectionList` key context. There they win over pane focus (Alt+Up/Down); elsewhere pane focus
  works as before. `keymap::conflicts` compares bindings per context, so the pair is no conflict;
  rebindable in Settings > Keyboard like every action.
- Folder and connection context menus: Move up, Move down (shortcut from the effective keymap via
  `menu::binding_label`), Move to folder... (dialog listing Top level and every folder in tree
  order, without the entry itself and its subfolders; the current place is disabled with a check).
- Command palette: both move actions are listed while the sidebar list had the focus.

### Undo
- Every move shows a toast (bottom right, autohide 5 s, a new move replaces it): "Moved "x"" with an
  Undo button. Undo restores the snapshot taken before the move (order, parents, sort mode) in the
  same profile only; entries added since stay, at the end.
