# LBF Files

**A fast file manager on the Windows shell** — part of [LBF Tools](https://github.com/LBF-Tools).

[فارسی](README.fa.md)

- **The whole shell namespace:** disks, This PC, network, Recycle Bin, zip files, phones — everything Explorer can open,
  because LBF Files uses the same shell folders. Disk folders take a fast path (26,000 items listed in ~30 ms).
- **Never freezes:** folders are listed and sorted in the background into a virtual list; huge folders appear at once.
- **Tabs and two panes**, a breadcrumb bar (click a part, or Ctrl+L / F4 / Alt+D to type a path, `shell:` name or
  `%variable%`), a navigation tree, and an instant filter (Ctrl+F).
- **Explorer's behaviour where it matters:** the real context menu (with "Open with", "Send to" and your shell
  extensions), Explorer's natural sort order, rename in place (F2, name selected without the extension), copy/cut/paste,
  delete to the Recycle Bin, properties, drag and drop to and from other apps, live refresh when files change.
- **Views:** details, list, and thumbnails (generated in the background).
- Keyboard first: Alt+←/→/↑, Backspace, Enter, F2, F5, Delete, Ctrl+C/X/V/A, Ctrl+T/W/Tab, Ctrl+Shift+N, Ctrl+H (hidden
  items), Ctrl+D (two panes), F6 (other pane), Alt+Enter.
- **Search** (type in the filter box, Enter or 🔍): the current folder and everything below it — instant through
  LBF Find's index when LBF Find is running (its query language works too: `report ext:pdf size:>1mb`), otherwise a
  background walk. Results show their folder; Esc returns.
- **Folder sizes** in the Size column, from LBF Find's index (when it is running).
- **Preview pane** (Alt+P): text and code, PDFs and Office files through installed preview handlers, and large thumbnails
  for pictures, videos and everything else.
- **File operations** through Windows' own engine (progress, "replace or skip", Ctrl+Z undo): Delete to the Recycle Bin
  (Shift+Delete: permanently), Ctrl+V paste (a cut moves), copy or move to the other pane — or hand copies to LBF Copy
  (☰ → "Copy and move with LBF Copy").
- **Inline tools** in the context menu: compress to ZIP or 7z, extract here, hashes (CRC32, MD5, SHA-1, SHA-256,
  BLAKE3), copy as path, open in a new tab, and "Rename with LBF Rename…" when it is installed.
- **Columns:** right-click the column header to add Date created, Attributes or Extension (or hide Type, Size, Date
  modified); drag to reorder, resize — kept between runs. "Reset columns" returns to the default.
- **Bookmarks** at the top of the tree: Ctrl+B bookmarks the current folder (again to remove), Ctrl+1…9 jumps to them;
  right-click a tree item to bookmark it or open it in a new tab.
- **Batch rename** (select several, F2): find and replace, text before and after (`#` = a running number), letter
  case, with a live preview that flags invalid and duplicate names; applied as one operation that one Ctrl+Z undoes (two if names are swapped).
- **Copy to… / Move to…** any folder from the context menu.
- **Archive preview:** ZIP, 7z, TAR, CAB… files list their contents in the preview pane.
- **Open folders in LBF Files** (opt-in, ☰ menu): add "Open in LBF Files" to folder and drive menus, and optionally
  make it what double-clicking a folder does. Only for your account; turn it off in the same menu or run
  `lbffiles --unregister`. Win+E and Explorer's taskbar button still open File Explorer.
- **Accessible:** every button has a name for screen readers and a tooltip.
- Tabs are restored next time. English and Persian (right-to-left) UI.

`lbffiles [folder …]` · `lbffiles --unregister` (undo "open folders in LBF Files")

## Install

Portable: download the zip from [Releases](https://github.com/LBF-Tools/lbf-files/releases), extract it anywhere and run
`lbffiles.exe`. The program is not signed yet, so Windows SmartScreen may warn on first start; `SHA256SUMS` on the release
page lets you check the download.

## Uninstall

1. In the menu, untick **“Open in LBF Files” on folder menus** if it is ticked. This also makes File Explorer open folders again. Do this first: otherwise Windows looks for LBF Files when you double-click a folder.
2. Close the program and delete the folder you extracted it to.
3. To delete your settings and data too, delete `%APPDATA%\LBF\files` and `%LOCALAPPDATA%\LBF\files`, as far as they exist.

With a file named `portable` next to the program, its data is in the `data` folder there instead. Preferences shared by all LBF
tools are in `%APPDATA%\LBF\common.toml`.

[Code signing policy](https://github.com/LBF-Tools/.github/blob/main/CODE_SIGNING.md) · [Privacy](https://github.com/LBF-Tools/.github/blob/main/PRIVACY.md)

MIT License.
