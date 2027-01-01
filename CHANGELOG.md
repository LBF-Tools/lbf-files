# Changelog

## 0.9.1 — 2027-01-01

- Fixed: the open tabs, and changed columns, were forgotten when Windows signed out, shut down or restarted.

## 0.9.0 — 2027-01-01

- Checked before the first release (2026-12-30). Fixed, all of them serious:
  - **Delete, copy or move right after changing the folder** worked with the names of the old list in the new folder.
  - **Renaming with F2:** the box opened empty, and every letter typed also opened the file.
  - **Renaming or dragging a search result** took a file of the same name in the searched folder instead.
  - A refresh while a name was typed, or a slow listing after "New folder", could rename another file or lose the name.
  - Sorting and filtering kept row numbers selected, not files.
  - Batch rename with names others still have (1 → 2, 2 → 3) and swapped names.
- Thumbnails and the picture preview often showed only the top left corner of a picture.
- Also: names in the right order in Persian, thumbnails no longer mirrored there, folders like "v1.2" keep their name when compressed, files that are only in the
  cloud are not downloaded for a menu or preview, thumbnails no longer pile up in memory, a question before opening more
  than 15 files, a search that was cut short says so.
- Extracting never replaces an existing file or folder: the new one becomes "name (2)" and is the one selected.
- Fix: renaming a file on disk with "Hide extensions for known file types" on no longer doubles the extension
  (`a.txt` → `b.txt` gave `b.txt.txt`); disk renames now pass the exact file name to the shell.
- Column customization: Date created, Attributes and Extension columns; show/hide from the header's context menu;
  order and widths (stored DPI-independent) kept in settings; "Reset columns".
- Bookmarks: a ★ section at the top of the tree, Ctrl+B to toggle, Ctrl+1…9 to jump, tree context menu (bookmark,
  open in new tab).
- Batch rename (F2 with several selected, or the context menu): find/replace, before/after text with `#` numbering,
  letter case, extensions optional; live preview flags invalid and duplicate names; one IFileOperation with an undo
  record.
- Copy to… / Move to… with a folder picker.
- Archive preview: contents of ZIP/7z/TAR/CAB… files (through lbf-archive) in the preview pane.
- Opt-in "open folders in LBF Files": a per-user verb on Directory and Drive, optionally the default; switching it off
  removes only what LBF Files wrote (never another tool's default); the command follows the exe if it moves;
  `lbffiles --unregister`.
- Accessibility: symbol buttons carry real names (read by Narrator and other screen readers through UI Automation) and
  tooltips; the symbols are drawn as icons.
- Ctrl+A selects the text in a text box and all items elsewhere.

## 0.5.0 — unreleased

- Search under the current folder: LBF Find's live index through the new `lbf-ipc` query API (instant, Find's query
  language), or a background walk when Find is not running; results with a Folder column; Esc returns.
- Folder sizes from LBF Find's index.
- Preview pane (Alt+P): text/code, shell preview handlers (shared with LBF Glance via `lbf-shell::preview`), thumbnails.
- File operations via IFileOperation on worker threads (Recycle Bin / permanent delete, paste honouring cut, copy/move
  to the other pane); optional hand-off to LBF Copy.
- Context menu: own items on top of the shell's (compress ZIP/7z, extract here, hashes, copy as path, open in new tab,
  show in folder, LBF Rename).
- Fixes: stale selection after refreshes (virtual list kept row numbers), filter racing a search, folder refreshes
  replacing search results.

## 0.1.0 — unreleased

The planned v0.1 (read-only browser) plus the everyday operations the shell provides:

- Shell-namespace browsing (IShellFolder) with a FindFirstFileEx fast path for disk folders; background listing and
  sorting into virtual lists; Explorer's natural order (StrCmpLogicalW), folders first, sortable columns.
- Tabs, optional second pane, breadcrumb bar with typed-path mode (paths, `shell:` names, `%variables%`), lazily loaded
  navigation tree, instant filter, live refresh through shell change notifications.
- Native context menu hosting (IContextMenu/2/3 — submenus such as "Open with" and "Send to" work), verbs by name
  (copy, cut, paste, delete, properties), opening with the default action, rename in place, new folder.
- Drag and drop: SHDoDragDrop as source; an IDropTarget forwarding to the shell's own target (dropping onto a folder
  row drops into it).
- Views: details, list, thumbnails (IShellItemImageFactory on background threads); per-file icons for programs and
  shortcuts resolved in the background; hidden items shown faded.
- Session: open tabs of both panes restored. English and Persian UI.
