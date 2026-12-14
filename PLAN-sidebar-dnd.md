## Sidebar drag and drop, manual order (feat/sidebar-dnd)

Spec: "Sidebar order: drag and drop, manual order" (SPEC-sidebar-dnd.md, to merge into docs/design.md).

- [x] `Profile::sort` (`name` / `manual`), share key list, loads old profiles unchanged
- [x] `src/order.rs`: move before/after/into, cycle check, Alt+Up/Down step targets, sort-by-name
      normalization, undo snapshot + restore (unit tests incl. save/load round trip and old files)
- [x] Sidebar: drag rows, insertion line, folder highlight, root outline, not-allowed cursor,
      auto-expand after 600 ms, auto-scroll at the edges, no drag while searching / read-only
- [x] Toast with Undo after every move
- [x] Context menus: Move up / Move down / Move to folder... (dialog); root menu: Order
- [x] Actions SidebarMoveUp/Down (Alt+Up/Down in the sidebar list only), palette entries,
      per-context conflict check
- [x] Tour scenes `06_sidebar_*` (drop line, folder highlight, real drop + toast, profile restored)
- [ ] Manual check by Jonas: drag a connection above/below another and into a collapsed folder
      (opens after a moment), drag a folder into another folder and to the empty area below the
      list, try dropping a folder into its own subfolder (not-allowed cursor), drag near the list's
      bottom edge (scrolls), Undo in the toast, Alt+Up/Down with a selected entry (and Alt+Up in a
      terminal still moves pane focus), right-click empty area > Order > Sort by name / Manual order,
      Move to folder... from the context menu, export + import a profile with manual order
