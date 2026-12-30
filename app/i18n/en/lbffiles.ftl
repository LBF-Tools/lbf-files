app-title = LBF Files
col-name = Name
col-modified = Date modified
col-type = Type
col-size = Size
filter-cue = Filter, or Enter to search subfolders…
loading = Loading…
items = { $n ->
    [one] 1 item
   *[other] { $count } items
}
selected = { $count } selected ({ $size })
filtered = filtered from { $total }
not-found = Windows cannot find “{ $path }”.
cannot-open = “{ $name }” cannot be opened.
new-folder = New folder
new-folder-failed = A new folder cannot be created here.
view-details = Details	Ctrl+Shift+1
view-list = List	Ctrl+Shift+2
view-thumbs = Thumbnails	Ctrl+Shift+3
show-hidden = Hidden items	Ctrl+H
dual-pane = Two panes	Ctrl+D
new-folder-menu = New folder	Ctrl+Shift+N
new-tab = New tab	Ctrl+T
folder-properties = Properties	Alt+Enter
selected-n = { $count } selected
col-folder = Folder
preview-pane = Preview pane	Alt+P
use-lbf-copy = Copy and move with LBF Copy
open-in-tab = Open in new tab
show-in-folder = Show in folder
copy-to-other = Copy to the other pane
move-to-other = Move to the other pane
copy-path = Copy as path
compress-zip = Compress to ZIP
compress-7z = Compress to 7z
extract-here = Extract here
hashes = Hashes (CRC32, MD5, SHA-1, SHA-256, BLAKE3)
rename-tool = Rename with LBF Rename…
copy-all = Copy all
working = Working…
searching = Searching for “{ $query }”…
search-disk-only = Search works in folders on disk.
results = { $n ->
    [one] 1 result
   *[other] { $count } results
} for “{ $query }”
results-shown = first { $shown } shown
via-find = instant, from LBF Find
via-walk = searched the folders (start LBF Find for instant results)
col-created = Date created
col-attributes = Attributes
col-extension = Extension
columns-reset = Reset columns
batch-title = Rename { $count } items
batch-find = Find
batch-replace = Replace with
batch-prefix = Before
batch-suffix = After
batch-start = Numbers from
batch-number-hint = # = number
batch-ext = Change extensions too
batch-go = Rename
batch-old = Name
batch-new = New name
batch-ready = { $n ->
    [one] 1 name changes.
   *[other] { $count } names change.
} Ctrl+Z in Explorer or here undoes it (swapped names: twice).
batch-problems = { $n ->
    [one] 1 name cannot be used — fix it first.
   *[other] { $count } names cannot be used — fix them first.
}
case-keep = Case unchanged
case-lower = lower case
case-upper = UPPER CASE
case-title = Title Case
rename-empty = empty name
rename-invalid = not allowed in file names
rename-duplicate = name already used
tip-back = Back (Alt+Left)
tip-forward = Forward (Alt+Right)
tip-up = Up one level (Alt+Up)
tip-refresh = Refresh (F5)
tip-menu = Menu
tip-newtab = New tab (Ctrl+T)
tip-closetab = Close tab (Ctrl+W)
tip-search = Search this folder and its subfolders (Enter)
bookmark-this = Bookmark this folder	Ctrl+B
bookmark-add = Bookmark
bookmark-remove = Remove bookmark
batch-menu = Rename all…	F2
copy-to = Copy to…
move-to = Move to…
open-in-files = Open in LBF Files
reg-verb = “Open in LBF Files” on folder menus
reg-default = Open folders in LBF Files
reg-default-ask = Open folders in LBF Files instead of File Explorer?
    Double-clicking a folder or drive (on the desktop, in Explorer, from other apps) will open LBF Files. Win+E and the Explorer taskbar button still open File Explorer. This is for your account only and can be undone from this menu at any time (or with “lbffiles --unregister”).
open-many = Open { $count } items at once?
results-partial = not everything was searched
