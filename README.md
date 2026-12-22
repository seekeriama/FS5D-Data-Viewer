**English** | [Tiếng Việt](README.vi.md)

# FS5D Data Viewer

Reads ISRA FS5D scanner period data directly (an `fs5d_YYYYMMDD_HHMM` folder or a `*.db.fs5d.zip` pack file) and the
defect images (`.bin` / `.bmp`). **No MySQL installation needed**; data is only read, never modified.

The main version is the **Rust + egui build** in [`rust/`](rust/) (a single `.exe`, nothing to install). The old
Python version (web UI) is still in the root folder for reference, see [the end of this page](#legacy-python-version).

The user interface is bilingual (**EN | VN** button); this documentation uses the English UI labels.

## Download and run

1. On GitHub open **Releases** and download `FS5D_Viewer-rust-windows.exe` (Linux: `FS5D_Viewer-rust-linux`).
2. Double-click to run: no installer, no Python, no WebView2. A period folder can be passed as an argument:
   ```powershell
   .\FS5D_Viewer-rust-windows.exe "\\server\MySQL\data\fs5d_20261119_0524"
   ```
3. First start without a period: go to **Settings** → open a period, a parent folder (searched 3 levels deep) or a
   pack file.

Test build of a branch: **Actions** → **Build FS5D_Viewer (Rust)** → **Run workflow** → download the *Artifacts*
`FS5D_Viewer-windows`. Every **Release** is built and gets the exe attached automatically.

## Tabs

| Tab | What it does |
|---|---|
| **Rolling Defect Map** | All defects on the glass ribbon (Y = time or length, X = CW), ribbon edges gross/net, length cuts and cross cuts. Filters for Type, Class, camera, plate (lane 1, 2, 3… / no plate), size, time; advanced Type × Class filter with presets. **Mouse wheel = scroll up/down**, Shift + wheel = scroll sideways, **Alt + wheel = zoom** along the length, Alt + Shift + wheel = zoom across; Zoom / Pan / Back / All. Optional **Plate ID** (`<cut>-<lane>`, e.g. `0412-1`, lane 1 = leftmost plate) shown inside each plate, in the tooltip, in the Mosaic view and in the CSV exports. With Plate ID on, the CSV exports also give the position inside the real plate: **Down_mm** (from the plate's leading cross cut, the upper one on the map), **Cross_Seq_mm** (from the rightmost length knife on the map, continuous across all plates), **Cross_Scanner_mm** (the opposite direction: from the leftmost length knife on the map, continuous across all plates) and **Cross_ERS_mm** (from the right edge of the defect's own plate); these positions are not shown in the program. The **Defect details** panel (6-channel image, 65 fields, 564 features, CSV / .bin export) keeps the width you drag it to and remembers it; list of the defects in the current view |
| **Mosaic view** | Image grid of the filtered defects, one channel or all 6, Boost contrast, arrow keys, PageUp/PageDown, Home/End; double-click opens the defect window |
| **Statistics** | Same filter panel as the map (Type, Class, camera, plate, size, start / end time). KPIs, defects over time grouped by Type (every type its own series) or Class, interval 10 min … 8 h on whole clock times, or the whole period. Mode **Count** or **Density** (defects per N m², N and the precision are chosen by the user); area = ribbon length × net width, or × the width of the chosen plates when the plate filter is on. Table per interval (with length m and area m²) that can be copied into Excel, distribution across the ribbon (CW), heat map of where the filtered defects sit inside the real plates (all plates or one plate; across = Cross (ERS) as % of the plate width, down = Down as % of the plate length, so 2016 / 2018 / 1202 plates are combined), Type × Class matrix |
| **Profile** | The `profile_*` tables (Optic Fineline, Zebra, Automotive, Degree Zebra), chart across CW, Mean trend with a Min…Max band; adjustable Y scale (Auto, outliers ignored, manual; Alt + wheel zoom, drag to pan, double-click = Auto) |
| **Data tables** | Every table of the period, paged, column filters (contains, =, !=, >, <, >=, <=), BLOB viewer, CSV export |
| **Library** | *Admin.* Defect library: select defects in the image grid and drop them on a target type (drag, click, or keys 1–9, 0, a–k). Every drop is copied straight into the library folder, so it still works after the period data is deleted. Ctrl/Shift + click, arrow keys, PageUp/PageDown, Home/End, Delete removes (Enter or Delete confirms), Ctrl+Z undoes. Target types from the Toolkit list or from a recipe (.xml). Export the defect list with features (.csv), import an ISRA Toolkit drop (drop.csv + .bin). **AI suggestion** of the type: see [below](#ai-suggestion) |
| **Classification** | *Admin.* Decision Tree like ISRA Toolkit (same tree for the same data): Split / Prune / Go, limits, confusion matrix, .xlsx report. **Write to recipe…** writes the leaf rules into a type-classification recipe (.xml) as a new file, with strict Greater than / Less than tests like the scanner (splits are `<` / `>`, a feature bounded on both sides gives two conditions, not In Range); the original file is not changed. **Simulate recipe…**: see [below](#simulate-recipe) |
| **Cut simulation** | *Admin (full level).* Cut the filtered defects of the period again with a virtual plate size (e.g. 2016 or SQC 1202 mm long, any width) and knife layout: lane count (or as many as fit in the net ribbon), knife block offset, first cross cut; or take them from the period's real knives. Per-lane table (plates, defects, defects per plate, % clean plates), plates by number of defects, heat map of where defects fall inside the plate, virtual knives drawn on the Rolling Defect Map. Export one CSV per defect (plate, X / Y inside the plate) and one per plate (defects per type). Only complete plates are counted |
| **Settings** | Open a period / parent folder / pack file, image folders, image channel names, class symbols and colours, feature name lists, memory |

The **EN | VN** button switches the language (the Library, Classification and Simulate tabs are English only). The
☀/🌙 button switches between light and dark. **Export pack…** at the top right: see [Pack files](#pack-files).
**Help → About** shows the version and the author's contact (email, homepage) for feedback and suggestions.

## Admin login

**🔒 Admin** button on the top bar. User name `QA`; the password is **not fixed**: the window shows a random
10-character code and the password is derived from that code by the QA department's rule (the rule is in
`rust/src/login.rs`). A new code is shown every time the window opens and after every wrong attempt; 5 wrong attempts
in a row lock it for 60 seconds.

Only Admin can use the Library and Classification tabs, the target type in the defect window and these Settings:
image channel names, symbols / class colours / types shown on open, feature name lists (the tabs are hidden, the
settings greyed out). The login lasts until **Log out** or until the program is closed. This keeps ordinary users out;
it is not strong security: to really protect the library, give only the QA group write access to the library folder
in Windows.

## Simulate recipe

Classification tab → **Simulate recipe…**: runs the type rules of a recipe (.xml, or the recipe being edited in Write
to recipe, including changes not exported yet) on the library defects and **gives the same result as
FS5D_Simulator** (verified on 664/664 defects with recipe V3.4). No more round trip through ISRA Toolkit → Excel →
simulation software.

- **Data** (left panel of the Classification tab): **Library** or **CSV file…**, a defect list CSV such as the image
  list **Export CSV**, the Library **Defect list with features** or an ISRA DataViewer CSV. The decision tree and
  Simulate then use the defects of the file (no images; the target type is the `Target type` column, else the
  scanner's type, so Simulate shows what a recipe changes compared with the scanner). **Reload** reads the files again.
  Several files can be picked at once (Ctrl/Shift): they are joined, duplicate Defect UUIDs are left out, and the
  left panel shows whether Type Name / Target type / Feature Set UUID were found. Prefer this to joining the files in
  Excel / Power Query, which can change decimals and empty columns.
- Takes the whole tab; **← Decision tree** goes back (the result is kept).
- **Classification Rate** box: > 95 % dark green, > 90 % light green, > 80 % yellow, otherwise red.
- **Classification Statistics**: result × target matrix like the Dr. Schenk PHC (numbered classes, correct cells
  green, wrong cells yellow, Σ, Purity, Accuracy, Unspecified). Click a cell to see exactly those defects.
- **Defect List** / **Mosaic View**: filters Target class, Result class, Only wrong, **Suspect** (target differs from
  both the scanner's type and the recipe result: a sign of a wrong drop), Find. Wrong rows / tiles are red. Mosaic
  shows one channel or all 6, double-click opens the 6 images.
- **Fix wrong drops on the spot**: select defects (Ctrl / Shift to add) → **Set target type** or keys 1–9, 0, a–k,
  **Remove from library** (Delete), **Undo** (Ctrl+Z), **Show in Library**. The library is saved at once and the
  simulation runs again.
- **Checks** (do the feature numbers in the recipe point at the right values?), for moving a recipe to another plant:
  1. automatic on every run (recipe feature set present, number of values, Side/Bank/Area fields present);
  2. load the Toolkit feature number list (offset computed, reports names that moved or only changed label);
  3. compare **by value** with the Excel file Toolkit exported for the same defects (matched by Defect UUID); when it
     passes, the layout is saved as confirmed;

  and **Compare with FS5D_Simulator result** for an end-to-end comparison.
- **Export .xlsx**: sheets Output (per defect), Statistics (matrix) and Run Info.

## Defect library folder

`library.json` (name, description, target types, one record per defect), `drop.csv` (ISRA Toolkit "Save drop"
format), and one subfolder per target type holding `<time>_<UUID>.bin` (6-channel image + features; built from the
`.bmp` when the scanner saves `.bmp`) and `<time>_<UUID>.json` (defect record + feature values). ISRA Toolkit can open
this folder (Open folder…, then Load drop… `drop.csv`).

## AI suggestion

The Library tab can suggest the target type of each defect from its 6 images with an image classifier trained on a
defect library. Two builds, same results:

- `FS5D_Viewer-rust-windows.exe`: the model runs on the CPU (nothing to install), on all cores but one; about
  20 ms per defect on a 15 W laptop CPU (30,000 defects in 10 minutes).
- `FS5D_Viewer-rust-windows-gpu.zip`: `FS5D_Viewer_GPU.exe` + `DirectML.dll`, keep both in the same folder. The model
  runs on the graphics card through DirectML (any DirectX 12 GPU: Intel, AMD, NVIDIA, onboard included), or on the
  CPU with ONNX Runtime when there is none. The Drop panel shows where it runs next to the model name.
  When a model is loaded, the GPU answers on a few test images are compared with the CPU ones. Some Intel integrated
  GPUs are right only for the first image of each batch: these run one image at a time (`GPU (DirectML, 1 at a
  time)`, same answers as the CPU). A GPU that is still wrong is not used (`CPU (ONNX Runtime; the GPU gave wrong
  results)`).
  Speed on a laptop with a Core Ultra 5 135U and its Intel integrated GPU (1 at a time): 10,000 defects in under
  1 minute, about 6 ms per defect, three times faster than the CPU build on the same laptop.
- `FS5D_Viewer-rust-linux-gpu.tar.gz`: the Linux build that uses the graphics card (the program and
  `libwebgpu_dawn.so`, keep them in one folder). The model runs through ONNX Runtime
  WebGPU (Dawn on Vulkan: NVIDIA, AMD or Intel, nothing but the graphics driver with Vulkan support is needed; check
  with `vulkaninfo`), or on the CPU with ONNX Runtime when there is no usable Vulkan GPU. The same checks as on
  Windows apply (answers compared with the CPU, the faster of GPU and CPU is kept); the Drop panel shows `GPU
  (WebGPU)` or `CPU (ONNX Runtime ...)` and the speed in images per second. It needs glibc 2.38 or newer (Ubuntu
  24.04, Debian 13, Fedora 39 or later; check with `ldd --version`). `FS5D_Viewer-rust-linux` stays the CPU
  build and also runs on older systems (Ubuntu 22.04).

- **Model…** (AI line of the Drop panel): choose a model folder holding `defect_model.onnx` and `model.json`
  (classes, a confidence threshold per type, figures of the training). The folder is remembered.
- **AI suggest**: runs the model on the selected defects, or on all shown ones when nothing is selected (only those
  it has not looked at yet; Cancel stops it). Each tile gets a badge at the top right: purple **AI Void 97%** when the
  probability reaches the threshold of that type, grey **AI ? Dirt 55%** when it is uncertain. A type whose threshold
  could not reach the target precision in training is always uncertain. Images are read by 8 threads (the best number measured on a 100 Mbps share; more were slower) while the model
  runs, and the status line ends with the speed: defects per second and how long the model waited for images (a high
  share means the reading is the bottleneck, e.g. a slow network share; a downloaded pack is then faster).
- **AI** filter above the mosaic: Suggested, Uncertain, Not run yet, No usable image, Suggests another type than the
  library, Suggests *type*, Uncertain *type* (uncertain, with that type as the best guess).
- **Accept suggestions** (open period only): puts the selected (or all shown) defects whose suggestion is above the
  threshold into the suggested target type, one drop per type (each undone with Ctrl+Z). Defects already in the
  library are never changed by it, and a model type that is not a target type of the library is not used (the panel
  warns about it).
- Every defect added while it has a suggestion keeps it in `library.json`: `ai_model` (model folder name), `ai_type`,
  `ai_conf`. This shows later which model suggested what, and how often the user changed it.

The models are made by the training scripts in the separate repository
[FS5D-AI-Training](https://github.com/seekeriama/FS5D-AI-Training) (Python + PyTorch): they read the library folders,
check the model on periods it has not seen, choose the thresholds and export the folder above.

## Pack files

**Export pack…** writes plain ZIP files that the program reads in place, without unpacking:

- `<period>.db.fs5d.zip`: the MySQL files of one period, stored uncompressed (tables are read at any position).
- `<period>.img_YYYYMMDD_HHh.fs5d.zip` (images of the period's defects) or `DefectImages_YYYYMMDD_HHh.fs5d.zip` (by
  time range): one hour of DefectImages, each image compressed on its own (about half the size).

Open the `.db.fs5d.zip` (Settings → open a pack file, or put it in the data folder). Image packs in the same folder,
in a configured image folder or next to it are used automatically. The source read speed is limited (20 MB/s by
default) so the scanner network is not choked; pause, resume and cancel are available. Command line:

```powershell
.\FS5D_Viewer.exe --pack --out D:\packs --period \\scanner\MySQL\data\fs5d_20261119_0524 --db --images \\scanner\DefectImages --mbps 20
.\FS5D_Viewer.exe --pack --out D:\packs --images \\scanner\DefectImages --from "2026-11-19 05:46" --to "2026-11-19 17:46" --hours 5,6
```

## How data is read, and memory

- **The period is not loaded into memory as a whole.** On open, the program reads the `defect` table once in the
  background (only the ~10 columns the map needs, about 30 bytes per defect: ~20–30 MB for 700,000 defects), the
  ribbon edges / knives, and builds the `defectimage` index. A defect's details, its features (`defectdata`), images,
  profiles and the other tables are read from disk when needed, through a small read window.
- **Network drives:** opening a period, reading the table summary and scanning the period list all run in the
  background (the window never shows "Not responding"). Periods are recognised by name (`fs5d_*`, `*.db.fs5d.zip`)
  and the list is only rescanned when the data folder changes.
- **No temporary files, no cache.** Settings are stored in the Registry `HKCU\Software\FS5D_Viewer` (Linux:
  `~/.config/fs5d_viewer/settings.json`), shared with the Python version. To delete all settings:
  ```powershell
  reg delete HKCU\Software\FS5D_Viewer /f
  ```
- Damaged or truncated data files (MyISAM, `.bin`, BMP) only report an error; they never crash the program.

## Data formats (decoded)

| File | Meaning |
|---|---|
| `*.frm` | MySQL 5.0.44 table structure (column names, types, position in the record) |
| `*.MYD` | MyISAM data: *Fixed* (defect, defecttotals, …) or *Dynamic* (defectimage, defectdata, profile_*, …) |
| `*.MYI` | MyISAM index: the header gives the row count and how each column is packed |

Main tables: `defect` (type, class, CW/DW position, size), `defectimage` (image path on the scanner), `defectdata`
(features), `profile_*`, `webposition` (ribbon edges, length cuts), `webevent` (cross cut = type 11),
`defecttotals`, `defectzonetotals`, `webdatatotals`. Reader: `rust/src/myisam.rs`.

**Defect images are not in the database**: `defectimage` only stores a path such as
`e:\DefectImages\2025\07\9\11\53\{GUID}_<DefectId>.bmp`. Copy the `DefectImages` folder and set it in Settings (or put
it next to the period folder); images are found by the GUID in the file name, so the folder tree does not have to be
kept.

**`.bin` file (6 channels)**, `rust/src/defectbin.rs`: the first 0x5F bytes match the `defectimage` record (Bank,
Camera, pixel position, Scale, UUID, OLE time, size), then six 8-bit images one after the other (`LinePitch × SizeY`
bytes per channel), and at the end the feature block + the defect record. The feature block (also
`defectdata.FeatureSetData`): "FS5D-ImageBlobber" = 564 values for defects with an image, "Profile Data" = 136 values
for optic defects; numbers only, no names. **Feature number in the recipe / Toolkit = position in the block + 19**
(numbers 0–18 are fields of the `defect` table). Channel order: **1 Optic · 2 TBF · 3 TDF · 4 RBF · 5 Faint ·
6 TBF-Raw** (editable in Settings).

### Verified

- 664 `.bin` files of T4 (633 defects) read by the program: **564/564 features match the values** in the columns of
  the same name in the Excel file exported by ISRA Toolkit. Toolkit number list: 551/551 names at offset 19; UF34–UF46
  differ only in label.
- Simulate recipe V3.4 on the 664 T4 defects: **664/664 identical** type and list of matching rule sets as
  FS5D_Simulator.
- CSV exported from the plant DataViewer and the `.bin` of the same defect: 564/564 values match in order;
  `defectdata` equals the `.bin`.
- `.bmp` images in DefectImages split into 6 channels are pixel-identical with the `.bin`.

## Build from source

```powershell
cd rust
cargo build --release
```

The program is `rust/target/release/FS5D_Viewer.exe`. Use the **MSVC** Rust toolchain (`rustup` default on Windows,
plus the Visual Studio C++ build tools and Windows SDK), the same as the GitHub Actions workflow. The **GNU** toolchain
needs MinGW (`dlltool`, `as`) to link. Options for testing and other command-line flags: see
[`rust/README.md`](rust/README.md).

## Legacy Python version

`fs5d_viewer.py` (web UI, `myisam.py`, `defectbin.py`, `defectcsv.py`, `static/` folder) is the first version and is no
longer developed. Run it with `python fs5d_viewer.py "<period folder>"` (Python 3.8+), package it with
`build_exe.bat`. The `build-exe.yml` workflow no longer builds it on a Release (releases only attach the Rust exe).
Its web UI is bilingual too: the Vietnamese texts in `static/index.html` are the keys of the dictionary in
`static/i18n.js`, which holds the English translations.

## License

Copyright (c) 2026 seekeriama.

FS5D Data Viewer is **dual-licensed**:

- **Open source: [GNU GPL v3.0](LICENSE)** (GPL-3.0-only). Anyone may use it free of charge, including in production
  at a company, and may change and share it. Anyone who distributes the program or a changed version must publish its
  full source code under the same GPL v3.0 and keep the copyright notice: it cannot be closed and sold as proprietary
  software.
- **Commercial license**: to use the code in a closed-source product, or for any terms other than the GPL, contact
  the author at kutnt@duck.com.

Contributions are accepted only if the contributor agrees that the author may also release them under the commercial
license, so that the dual licensing stays possible.
