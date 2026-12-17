# FS5D Data Viewer, Rust + egui version

A native rewrite of FS5D Data Viewer (the Python + web page version in the repository root).
It reads the same ISRA FS5D MyISAM period folders and `.bin` defect images, but uses much less RAM:
the defect table is kept as compact columns (about 30 bytes per defect) and everything else is
read from disk when it is needed, through a small read window instead of loading whole files.

The Python version and its workflow (`build-exe.yml`) are not changed.

## Get the .exe (no Rust needed on your PC)

Each **Release** has `FS5D_Viewer-rust-windows.exe` (and a Linux build) attached. For a test build of a branch:

1. On GitHub, open **Actions** → **Build FS5D_Viewer (Rust)** → **Run workflow**.
2. Pick `windows` (or `linux` / `both`) and start it.
3. When the run is green, download **FS5D_Viewer-windows** from the run's *Artifacts* section.
   It is a zip with one file, `FS5D_Viewer.exe`. No installer, no Python, no WebView2.

## Tabs

| Tab | What it does |
| --- | --- |
| Rolling Defect Map | Defect map (time or length on Y); mouse wheel moves up / down, Shift + wheel sideways, Alt + wheel zooms along the map, Alt + Shift + wheel across; filters (type, class, camera, size, time), advanced Type × Class filter with named presets, knives and ribbon edges, defect details with images, features and UUID (the panel keeps the width you set and remembers it), Defects list (collapsible), export CSV / .bin |
| Mosaic | Image grid of the filtered defects, one channel or all 6, contrast boost, keyboard navigation; double-click opens the defect window |
| Library | Admin only. Defect library (English UI): pick defects of the open period in a mosaic (left: filters, right: Drop panel) and drop them on a target type (drag, click, or keys 1–9, 0 and a–k; the common types Bubble, Stone, Knot, Top_Tin, Tin Stain, Tin Oxide, Tin (Bottom), Void, Dirt, Rollermark come first). Every drop is copied into the library folder at once, so the library keeps working after the period data is deleted. Box select, Ctrl/Shift + click, arrow keys, PageUp/PageDown, Home/End, Delete removes (Enter or Delete confirms), Ctrl+Z undoes. Show the open period or the library itself. Target types: built-in Toolkit list or Load recipe (.xml). Export a defect list with features (.csv), import an ISRA Toolkit drop (drop.csv + .bin files) |
| Classification | Admin only. Decision tree (English UI), the ISRA Toolkit's Decision Tree on the defects of the open library: pick the target types to use, the columns the tree may use (ISRA feature columns only, My feature list (one name per line or a JMP column list; Names not found…), or all number columns incl. record fields; names left out), Split / Prune / Go / Reset, minimum size split, max depth, min LogWorth, features left out, candidates of the selected node, leaf report, confusion matrix, Tree report (.xlsx). **Write to recipe…** puts the rules of the chosen leaves into a type-classification recipe (.xml): into an existing block or a new class, add or replace, recipe feature numbers (list import and template). Apply for each type, Undo last, then Export to a new file `<recipe>_DT_<time>.xml`; the chosen recipe file is never changed. Rules use the scanner's strict tests: splits are value < cut / value > cut (the cut never equals a data value, also as f32), and a feature bounded on both sides becomes Greater than + Less than, not In Range (which includes its limits). Same data gives the same tree as the Toolkit (R09 or later). **Simulate recipe…** runs the type rules of a recipe (.xml, or the one in Write to recipe with its applied changes) on the library defects like FS5D_Simulator (same tests, Single precision, first matching rule set wins; 664/664 equal on the T4 sample). It fills the tab (← Decision tree goes back) and looks like the Dr. Schenk PHC reclassification view: Classification Rate box (> 95 % dark green, > 90 % light green, > 80 % yellow, else red); Classification Statistics (result × target matrix, Σ, Purity, Accuracy, Unspecified; click a cell to see those defects); Defect List and Mosaic View with Target / Result filters, Only wrong, Suspect (target differs from scanner type and result), Find; fix wrong drops in place (select, Set target type or keys 1–9, 0, a–k, Remove, Undo, Show in Library; the simulation runs again); Checks that the recipe numbers point at the right values: 1) automatic, 2) the plant's Toolkit feature number list, 3) by value against a Toolkit export (Defect UUID), plus Compare with a FS5D_Simulator result; Export .xlsx (Output, Statistics, Run Info) |
| Statistics | KPIs, defects over time (10/30/60 min), distribution across the ribbon (CW), Type × Class matrix |
| Data table | Every table of the period, paged, column filter (contains, =, !=, >, <, >=, <=), BLOB viewer, CSV export |
| Profile | profile_* tables (Optic Fineline, Optic Zebra, Optic Automotive, Degree Zebra), profile chart, Mean trend with Min…Max band, ↑/↓ to move |
| Settings | Open a period or a parent folder (searched 3 levels deep), image folders, channel names, symbols and class colours, feature name lists, memory |

**Admin login** (🔒 Admin button in the top bar): user name `QA`; the password is not fixed: the window shows a random
10-character code and the password is derived from it by the QA rule (`src/login.rs`). A new code each time the window opens
and after a wrong answer; 5 wrong answers in a row lock the login for 60 s.
Library and Classification tabs, the target type in the defect window, and the Settings sections Image channel names,
Symbols / class colours / types shown on open, and Feature name lists are for the admin only (the tabs are hidden,
the sections greyed out). The login lasts until Log out or the app closes. It keeps casual users out; it is not strong
security (the rule is in the program); protect a library folder with Windows write permissions for the QA group.

**Defect window** (double-click a tile, in Mosaic or Library): all channel images (contrast stretched or raw, click one to
enlarge and read pixel values), key sizes, Features and Record tabs, Previous / Next (←/→), and the library target type
(keys 1–9, 0 and a–k set it and go to the next defect).

**Library folder**: `library.json` (name, description, target types, one record per defect), `drop.csv` (ISRA Toolkit
"Save drop" format), and per target type a sub-folder with `<time>_<UUID>.bin` (the image file, 6 channels + features;
built from the .bmp files when the scanner saved .bmp) and `<time>_<UUID>.json` (defect row + feature values). The
ISRA Toolkit can open the folder (Open folder…, then Load drop… drop.csv).

**Network shares**: opening a period (folder check, table summary) and listing the periods of the data folder run in the
background, so the window keeps responding; periods are listed by name (`fs5d_*`, `*.db.fs5d.zip`) and the list is scanned
again only when the data folder changes.

Settings are shared with the Python version (Windows registry `HKCU\Software\FS5D_Viewer`;
on Linux `~/.config/fs5d_viewer/settings.json`).

## Pack files (copy a period as a few big files)

**📦 Export pack…** (right of the tabs) writes ordinary ZIP files that the viewer opens in place, without extracting:

* `<period>.db.fs5d.zip`: the MySQL files of one period, stored (not compressed) so tables are read at any offset.
* `<period>.img_YYYYMMDD_HHh.fs5d.zip` (by period: only images whose defect UUID is in the period) or
  `DefectImages_YYYYMMDD_HHh.fs5d.zip` (by a typed time range): one DefectImages hour folder, minute folders
  outside the range left out, each image deflated (about half the size).

Open the `.db.fs5d.zip` (Settings → Open pack file, or put it in the data folder). Image packs in the same folder,
in the configured image folders, or next to them are used automatically; the top bar shows which hours have images.
Reading the source is limited (default 20 MB/s) so the scanner network is not flooded; pause, resume and cancel
are in the dialog, unfinished files end in `.part`, and packs that already exist are skipped.

Command line (same exe):

```
FS5D_Viewer.exe --pack --out D:\packs --period \\scanner\MySQL\data\fs5d_20261119_0524 --db --images \\scanner\DefectImages --mbps 20
FS5D_Viewer.exe --pack --out D:\packs --images \\scanner\DefectImages --from "2026-11-19 05:46" --to "2026-11-19 17:46" --hours 5,6
```

## Build it yourself

```
cd rust
cargo build --release
```

The program is `target/release/FS5D_Viewer(.exe)`. You can pass a period folder as the first argument.
With the GNU Rust toolchain, linking needs MinGW (`dlltool`, `as`); the GitHub workflow is the easy way.

For testing: `FS5D_TAB=map|mosaic|stats|profile|tables|library|classify|settings` opens that tab first,
`FS5D_DT_GO=1` grows the decision tree at start, `FS5D_DT_RECIPE=<xml>` opens Write to recipe with that recipe,
`FS5D_LIB_IMPORT=<drop.csv>` imports an ISRA Toolkit drop into the open library,
`FS5D_BIN=<file.bin>` opens one .bin file, `FS5D_Viewer --dump <period folder> <table> [n]`
prints rows as JSON and `FS5D_Viewer --bininfo <files.bin>` prints what was read from .bin files.
