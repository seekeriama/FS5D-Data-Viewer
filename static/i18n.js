/* FS5D Data Viewer - English / Vietnamese.
   The page is written in Vietnamese. In English mode every text node and title/placeholder attribute is
   translated as it appears (a MutationObserver catches what the scripts render later), and switching back
   restores the original text. Text drawn on canvases and dialog texts go through T().

   Lookup order for one piece of text:
     1. exact match in DICT (whitespace collapsed)
     2. FALLBACK: replace every known phrase inside it (longest first) + "number + noun" rules
   To add a translation: add a line to DICT. */
'use strict';

const DICT = {
  // ---- tabs, top bar
  'Bản đồ lỗi': 'Rolling Defect Map', 'Danh sách ảnh': 'Mosaic view', 'Thống kê': 'Statistics', 'Bảng dữ liệu': 'Data tables',
  'Cài đặt': 'Settings', 'Bắt đầu': 'Start', 'Kết thúc': 'End', 'Chiều dài': 'Length', 'Tổng lỗi': 'Total defects',
  'Chọn period dữ liệu': 'Select data period',
  'Mosaic view: xem ảnh của tất cả lỗi theo bộ lọc của Bản đồ lỗi': 'Mosaic view: images of all defects, with the Defect map filter',
  // ---- filter panel
  'Bộ lọc': 'Filters', 'Đặt lại': 'Reset', 'Loại lỗi (Type)': 'Defect type', 'tất cả / bỏ': 'all / none',
  'Kích thước (mm)': 'Size (mm)', 'Thời gian (HH:MM)': 'Time (HH:MM)', 'Đang hiển thị': 'Showing',
  'Giờ bắt đầu, 24h (ví dụ 13:30)': 'Start time, 24h (e.g. 13:30)', 'Giờ kết thúc, 24h (ví dụ 17:00)': 'End time, 24h (e.g. 17:00)',
  // ---- map
  'Vùng xem:': 'View:',
  'Trục Y: Giờ': 'Y axis: Time', 'Đơn vị trục dọc': 'Vertical axis unit', 'Cỡ': 'Size',
  'Cỡ biểu tượng lỗi trên bản đồ': 'Size of the defect symbols on the map',
  '⬚ Zoom vùng': '⬚ Box zoom', '✋ Kéo': '✋ Pan', '↶ Lùi': '↶ Back', 'Toàn bộ': 'All',
  'Kéo chuột trái để khoanh vùng cần phóng to': 'Drag with the left mouse button to box-zoom into an area',
  'Kéo chuột trái để di chuyển bản đồ (chuột phải luôn kéo được)': 'Drag with the left mouse button to pan (the right button always pans)',
  'Quay lại vùng xem trước': 'Back to the previous view', 'Phóng to': 'Zoom in', 'Thu nhỏ': 'Zoom out', 'Toàn bộ period': 'Whole period',
  'Thanh cuộn thời gian: kéo khung sáng để di chuyển, bấm vào chỗ khác để nhảy tới đó. Vạch xám = mật độ lỗi.':
    'Time scrollbar: drag the highlighted box to move, click elsewhere to jump there. Grey bars = defect density.',
  'CD (mm) — bề ngang băng kính': 'CD (mm) — across the glass ribbon',
  'Đang đọc bảng defect…': 'Reading the defect table…', '(lần đầu mất ~10 giây, sau đó dùng cache)': '(first time takes ~10 s, then it is cached)',
  'Lỗi đọc defect:': 'Error reading defects:', 'Lỗi:': 'Error:',
  'Hiển thị trên bản đồ': 'Show on map', 'Dao cắt dọc (ngoài / trong)': 'Length cuts (outer / inner)', 'Dao cắt ngang': 'Cross cut',
  'Mép băng (gross / net)': 'Ribbon edges (gross / net)', 'dao cắt ngang: phóng to để thấy': 'cross cuts: zoom in to see them',
  'Tấm vừa cắt dài': 'Plate just cut, length',
  'Đã chọn': 'Selected', 'lỗi': 'defects', '⬇ Xuất CSV': '⬇ Export CSV', 'Bỏ chọn': 'Clear selection', 'Chọn hết vùng xem': 'Select all in view',
  'Chọn hết': 'Select all', 'Chọn tất cả lỗi đang nằm trong vùng xem của bản đồ': 'Select every defect in the current map view',
  'Chọn tất cả lỗi trong lưới (theo bộ lọc)': 'Select every defect in the grid (current filter)',
  'Ctrl + bấm: thêm/bỏ một lỗi · Shift + bấm: chọn liền một dải': 'Ctrl + click: add/remove a defect · Shift + click: select a range',
  'Tải về file CSV của lỗi này, giống file xuất từ DataViewer nhà máy': 'Download this defect as CSV, like the plant DataViewer export',
  'Không xuất được CSV:': 'Could not export CSV:', 'Chưa chọn lỗi nào': 'No defect selected', 'Chọn': 'Select',
  'lỗi? Xuất CSV nhiều lỗi như vậy có thể mất vài phút và file rất lớn.': 'defects? Exporting that many to CSV can take minutes and makes a very large file.',
  '⏻ Thoát': '⏻ Quit', 'Tắt chương trình FS5D Viewer (máy chủ local)': 'Shut down FS5D Viewer (local server)',
  'Tắt chương trình FS5D Viewer?': 'Shut down FS5D Viewer?', 'FS5D Viewer đã tắt. Bạn có thể đóng tab này.': 'FS5D Viewer has shut down. You can close this tab.',
  '⬇ Xuất': '⬇ Export', 'Tải danh sách này về dạng file .txt (mỗi dòng: số = tên)': 'Download this list as a .txt file (one "number = name" per line)',
  'Đã xuất': 'Exported', 'tên': 'names',
  'Không lưu được file:': 'Could not save the file:',
  // ---- defect list / details
  'Giao diện theo hệ thống': 'Theme: follow system', 'Giao diện sáng': 'Light theme', 'Giao diện tối': 'Dark theme',
  'RAM chương trình đang dùng:': 'RAM used by the program:', 'Giải phóng bộ nhớ': 'Free memory', 'riêng': 'private',
  'Bảng dữ liệu được đọc trực tiếp từ file (.MYD). Phần đã đọc được Windows giữ lại như bộ đệm và tính vào RAM của chương trình; chương trình tự trả lại phần này cho Windows sau khoảng 15 giây không thao tác, và chỉ giữ tối đa 2 period trong bộ nhớ. Nút "Giải phóng bộ nhớ" làm việc đó ngay, đóng các period khác và xóa các bảng tra cứu tạm (sẽ tự tạo lại khi cần).': 'Tables are read straight from the .MYD files. Windows keeps what was read as a cache and counts it as the program\'s RAM; the program hands it back to Windows after about 15 s without activity, and keeps at most 2 periods in memory. "Free memory" does this now, closes other periods and clears temporary lookup tables (rebuilt when needed).',
  '▾ Thu nhỏ': '▾ Collapse', '▴ Mở rộng': '▴ Expand', 'Thu nhỏ / mở rộng danh sách để bản đồ rộng hơn': 'Collapse / expand the list to give the map more room',
  'Nâng cao…': 'Advanced…', 'Bộ lọc nâng cao: chọn Class cho từng loại lỗi (Type × Class), lưu thành bộ lọc có tên': 'Advanced filter: pick the classes for each defect type (Type × Class), saved as a named filter',
  'Bộ lọc nâng cao': 'Advanced filter', 'Sửa': 'Edit', 'Tắt': 'Off', 'Bộ lọc nâng cao — Type × Class': 'Advanced filter — Type × Class',
  'Mới…': 'New…', 'Đổi tên…': 'Rename…', 'Xóa': 'Delete', 'Chỉ loại có trong period': 'Only types in this period',
  'Lưu & áp dụng': 'Save & apply', '(bộ lọc chưa lưu)': '(unsaved filter)',
  'Tích hết': 'Fill all', 'Bỏ tích hết': 'Erase all', 'Tích': 'Fill', 'Bỏ tích': 'Erase', 'Bộ lọc này giữ': 'This filter keeps',
  'lỗi của period': 'defects of the period', 'chưa lưu': 'not saved', 'Bỏ các thay đổi chưa lưu?': 'Discard unsaved changes?',
  'Tên bộ lọc:': 'Filter name:', 'Tên bộ lọc mới:': 'New filter name:', 'Tên mới:': 'New name:',
  'Đã có bộ lọc tên này. Ghi đè?': 'A filter with this name exists. Overwrite?', 'Xóa bộ lọc': 'Delete filter',
  'Không lưu được bộ lọc': 'Could not save the filter',
  'Bản đồ lỗi trên băng kính': 'Rolling Defect Map', 'Danh sách lỗi trong vùng xem': 'Defects list',
  'Danh sách lỗi': 'Defects list', 'Xuất CSV (đã lọc)': 'Export CSV (filtered)', 'Thời gian': 'Time',
  'Chi tiết lỗi': 'Defect details', 'Nhấn vào một lỗi trên bản đồ hoặc trong danh sách.': 'Click a defect on the map or in the list.',
  '↑/↓ để chuyển': '↑/↓ to move', '←/→ để chuyển': '←/→ to move', 'DW từ đầu period': 'DW from period start',
  'Đang tải…': 'Loading…', 'Phóng to: nhấn': 'Click to enlarge', 'Đóng': 'Close',
  'Không tìm thấy file ảnh (camera': 'Image file not found (camera', 'Cài đặt thư mục ảnh…': 'Image folder settings…',
  'Không có bản ghi ảnh cho lỗi này.': 'This defect has no image record.', 'Lỗi mở ảnh': 'Error opening the image',
  'Tất cả': 'All', 'trường của bảng defect': 'fields of the defect table', 'Ảnh lỗi': 'Defect image',
  '⬇ Xuất .bin': '⬇ Export .bin', 'Tải về file .bin của lỗi này (6 kênh ảnh + đặc trưng)': 'Download this defect as a .bin file (6 image channels + features)',
  'Đang tạo file…': 'Creating file…', '✓ Đã xuất': '✓ Exported', '✓ Đã xuất (file gốc)': '✓ Exported (original file)',
  'Không xuất được .bin:': 'Could not export .bin:', 'Lỗi này không có ảnh nên không xuất được .bin': 'This defect has no images, so no .bin can be exported',
  'Kênh': 'Channel', 'Kênh:': 'Channel:', 'Không có kênh': 'No channel',
  // ---- features
  'Đặc trưng (features)': 'Features', 'Mở để tải…': 'Open to load…', 'Ẩn giá trị 0': 'Hide zero values', 'Tìm tên đặc trưng…': 'Search feature name…',
  'Chưa chọn danh sách tên → đánh số #0, #1… (thêm file .txt trong Cài đặt)': 'No name list selected → numbered #0, #1… (add a .txt file in Settings)',
  'Tên theo danh sách:': 'Names from list:', 'Khối đặc trưng': 'Feature block', 'Cột F0…F19 (bảng defectdata)': 'Columns F0…F19 (defectdata table)',
  'Lỗi này không có dữ liệu đặc trưng.': 'This defect has no feature data.',
  'Đang tải… (lần đầu mỗi period mất vài giây để lập chỉ mục)': 'Loading… (the first time per period takes a few seconds to build the index)',
  'trong danh sách, giá trị': 'in the list, value',
  // ---- mosaic
  'Danh sách ảnh (Mosaic)': 'Mosaic view', 'Cả 6': 'All 6', 'Hiện cả 6 kênh trong mỗi ô': 'Show all 6 channels in each tile',
  'Cỡ ô': 'Tile size', 'Tăng tương phản': 'Enhance contrast', 'Chỉ vùng xem bản đồ': 'Only the map view area',
  'Chỉ hiện các lỗi đang nằm trong vùng xem của Bản đồ lỗi': 'Only show defects inside the current Defect map view',
  'sắp theo thời gian': 'sorted by time', 'Ảnh & thông tin lỗi': 'Images & defect info',
  'Chọn một ô ảnh, hoặc chọn một lỗi bên Bản đồ lỗi.': 'Select an image tile, or a defect on the Defect map.',
  'Không có ảnh': 'No image', 'Không tìm thấy ảnh cho lỗi này.': 'No images found for this defect.',
  'Chưa khai báo thư mục ảnh (tab Cài đặt).': 'No image folder set (Settings tab).',
  'Đang quét thư mục ảnh, thử lại sau ít giây.': 'Scanning the image folders, try again in a few seconds.',
  'Chưa khai báo thư mục ảnh lỗi nên chưa hiện được ảnh. Vào tab': 'No defect image folder is set, so images cannot be shown. Go to the',
  'để chỉ đường dẫn thư mục DefectImages (chứa file .bin hoặc .bmp).': 'tab to set the DefectImages folder (containing .bin or .bmp files).',
  'Đang quét tên file trong thư mục ảnh… ảnh sẽ hiện dần.': 'Scanning file names in the image folders… images will appear gradually.',
  'THÔNG TIN LỖI (database)': 'DEFECT INFO (database)', 'FILE ẢNH': 'IMAGE FILE', 'Đường dẫn': 'Path', '(không tìm thấy)': '(not found)',
  'lỗi này không có trong period đang mở': 'this defect is not in the open period', 'Đang đọc file…': 'Reading the file…',
  // ---- statistics
  'Xu hướng số lỗi theo thời gian': 'Defect count over time', '10 phút': '10 min', '30 phút': '30 min', '1 giờ': '1 hour',
  'Phân bố theo bề ngang băng (CW)': 'Distribution across the ribbon (CW)', 'ô 100 mm': '100 mm bins',
  'Ma trận Type × Class (theo bộ lọc hiện tại)': 'Type × Class matrix (current filter)', 'Tổng': 'Total', 'Tổng:': 'Total:',
  'Lỗi (theo bộ lọc)': 'Defects (filtered)', 'Lỗi / km băng': 'Defects / km of ribbon', 'Lỗi / giờ': 'Defects / hour',
  'Lỗi class ≥ 5': 'Defects class ≥ 5', 'Loại nhiều nhất': 'Most frequent type', 'Khác': 'Other',
  // ---- profile
  'Profile theo bề ngang (CW)': 'Cross-web profile (CW)', 'Xu hướng Mean theo thời gian': 'Mean trend over time',
  'dải mờ = Min…Max': 'shaded band = Min…Max', 'Không có dữ liệu profile': 'No profile data',
  // ---- data tables
  'Bảng trong database': 'Database tables', 'Bảng': 'Table', 'Số dòng': 'Rows', 'Dạng': 'Format', 'Chọn một bảng': 'Select a table',
  'Lọc:': 'Filter:', 'Lọc': 'Filter', 'Bỏ lọc': 'Clear filter', 'Xuất CSV': 'Export CSV', 'giá trị': 'value', 'tới dòng': 'go to row',
  '0 dòng': '0 rows', 'Tải file .bin': 'Download .bin file', '(lọc quét toàn bảng, có thể mất vài giây)': '(filtering scans the whole table, may take a few seconds)',
  'Bảng này lớn (': 'This table is large (', 'MB). Xuất CSV có thể mất vài phút. Tiếp tục?': 'MB). Exporting to CSV may take a few minutes. Continue?',
  // ---- settings
  'Mở mốc thời gian khác': 'Open another period', '📂 Chọn thư mục…': '📂 Choose folder…', 'Mở': 'Open',
  'hoặc dán đường dẫn: G:\\...\\fs5d_20250709_2352': 'or paste a path: G:\\...\\fs5d_20250709_2352',
  'Thư mục này chứa các khung thời gian sau — chọn một:': 'This folder contains these periods — choose one:',
  'Thư mục này không phải period FS5D và không chứa period nào.': 'This folder is not an FS5D period and contains no periods.',
  'Đang mở hộp thoại…': 'Opening dialog…', 'Chọn thư mục': 'Choose a folder', 'Chọn file .bin': 'Choose a .bin file',
  'Thư mục ảnh lỗi (DefectImages)': 'Defect image folders (DefectImages)', '📂 Thêm thư mục…': '📂 Add folder…', 'Lưu': 'Save',
  'Đã lưu.': 'Saved.', '(không tồn tại!)': '(does not exist!)', '— đang quét tên file…': '— scanning file names…',
  'Ký hiệu loại lỗi & màu class (bản đồ lỗi)': 'Defect type symbols & class colours (defect map)', 'Khôi phục mặc định': 'Restore defaults',
  'Ký hiệu': 'Symbol', 'Số lỗi': 'Defects', 'Màu': 'Colour', '✓ nhà máy': '✓ plant', 'tạm': 'placeholder', 'đã chỉnh': 'edited',
  'Xóa mọi chỉnh sửa ký hiệu/màu và dùng lại mặc định?': 'Remove all symbol/colour changes and use the defaults again?',
  'Tròn đặc': 'Filled circle', 'Tròn rỗng': 'Hollow circle', 'Tròn có chấm': 'Circle with dot', 'Vuông đặc': 'Filled square',
  'Vuông rỗng': 'Hollow square', 'Thoi đặc': 'Filled diamond', 'Thoi rỗng': 'Hollow diamond', 'Tam giác đặc': 'Filled triangle',
  'Tam giác rỗng': 'Hollow triangle', 'Tam giác ngược': 'Inverted triangle', 'Chữ thập đặc': 'Filled cross (+)', 'Chữ X mảnh': 'Thin X',
  'Chữ X đặc': 'Filled X', 'Đồng hồ cát đặc': 'Filled hourglass', 'Đồng hồ cát rỗng': 'Hollow hourglass', 'Hoa 4 cánh': 'Four-petal flower',
  'Dấu sao *': 'Asterisk *', 'Ngôi sao': 'Star', 'Vạch dọc': 'Vertical bar', 'Vạch ngang': 'Horizontal bar', 'Chấm nhỏ': 'Small dot',
  'Chưa chọn period dữ liệu. Vào Cài đặt → Mở mốc thời gian khác.': 'No data period selected yet. Go to Settings → Open another period.',
  'Tên kênh ảnh': 'Image channel names', 'Hiện khi mở': 'Show on open',
  'Loại lỗi được bật sẵn khi mở period và khi bấm Đặt lại': 'Defect types switched on when a period is opened and by Reset',
  'Tên đặc trưng (features)': 'Feature names', '📂 Thêm file .txt…': '📂 Add .txt file…', 'Danh sách': 'List', 'Số tên': 'Names',
  'Không dùng tên (chỉ số thứ tự)': 'No names (index numbers only)', 'Độ lệch': 'Offset', 'tự động': 'auto', '✕ Xóa': '✕ Delete',
  'Đã thêm': 'Added', 'và chọn làm danh sách đang dùng.': 'and selected it as the active list.',
  'Không đọc được tên đặc trưng nào. Mỗi dòng cần dạng "số = tên" (ví dụ "19 = Dist. Length BB").':
    'No feature names could be read. Each line must look like "number = name" (e.g. "19 = Dist. Length BB").',
  'Bộ nhớ của chương trình': 'Program memory', 'Quên tất cả': 'Forget all', 'Xóa cache': 'Clear cache',
  'Thư mục period đã nhớ': 'Remembered period folders', 'đang mở': 'open', 'không còn trên ổ đĩa': 'no longer on disk',
  'Thư mục mẹ đang dùng': 'Current parent folder', '✕ Quên': '✕ Forget', 'Quên thư mục này': 'Forget this folder', 'Không nhớ thư mục nào (ngoài period đang mở).': 'No remembered folders (besides the open period).',
  'Cache hiện có': 'Cache holds', 'Đã xóa': 'Deleted',
  'Quên tất cả thư mục period đã nhớ? (Dữ liệu trên ổ đĩa không bị xóa.)': 'Forget all remembered period folders? (No data on the disk is deleted.)',
  'Xóa toàn bộ cache? Lần mở sau mỗi period sẽ chậm hơn (~10 giây).': 'Clear the whole cache? The next opening of each period will be slower (~10 s).',
  'Xem một file ảnh lỗi .bin': 'View a single .bin defect file', '📂 Chọn file .bin…': '📂 Choose .bin file…',
  'hoặc dán đường dẫn file .bin': 'or paste the .bin file path',
  'Hết thời gian chờ chọn': 'Selection timed out', 'Dữ liệu gửi lên quá lớn': 'Upload too large', 'JSON không hợp lệ': 'Invalid JSON',
};

// Settings help paragraphs: whole paragraphs, in the order they appear in the Settings tab
const SETTINGS_HELP_EN = [
  'Choose an <span class="mono">fs5d_YYYYMMDD_HHMM</span> folder (it contains the .frm/.MYD/.MYI files). You can also choose a parent folder (for example <span class="mono">5D MySQL</span>) and then pick a period from the list that appears. Periods that sit next to each other are also listed in the period selector on the top bar.',
  'The database only stores the image paths on the scanner (for example <span class="mono">e:\\DefectImages\\2025\\07\\9\\11\\53\\{…}_1.bmp</span>), not the images. Copy the <b>DefectImages</b> folder from the scanner and choose it here (one folder per line). The folder structure does not have to be kept: image file names contain a unique GUID, so images are found whether you copy the whole <span class="mono">2025\\07\\9\\…</span> tree, a single subfolder, or put everything in one flat folder. <b>Choose the root <span class="mono">DefectImages</span> folder</b> (subfolders are scanned too) rather than a single hour folder, so images of every hour are found. A <span class="mono">DefectImages</span> folder next to the period folder is also found automatically.',
  'Each defect has 6 images (channels). The default order comes from comparing the plant DataViewer\'s per-channel image export with the .bin file of the same defect: channel 3 = TDF matches 99.95% of the pixels; the other channels match by noise level and correlation. If your scanner differs, edit the names and click Save.',
  'Like the plant FS5D DataViewer: <b>symbol = defect type</b>, <b>colour = class</b>. Symbols marked <b>✓</b> come from the plant DataViewer legend; <b>placeholder</b> symbols were chosen by this program because they were not in that legend — change them to match your scanner and click Save.',
  'The database and the .bin files only store the <b>values</b> of the features, not their names. Add the plant\'s feature name list (.txt) — one line per feature, <span class="mono">number = name</span> (for example <span class="mono">19 = Dist. Length BB</span>) — so the Features section shows the right names. Each plant/recipe can have its own list: add several files and select the one in use.',
  '<b>Offset</b> = the list number of the first value. Leave it empty to calculate it automatically (number of names − number of values; 19 for a list of 583 names and 564 values — verified on the data: diagonal = √(length²+width²) and Hist 1%…99% increasing only hold with offset 19). The list only applies to the "FS5D-ImageBlobber" block (defects with images).',
  'Period folders the program remembers. The period selector on the top bar lists the periods <b>next to</b> the open period and next to the folders below. Removing a folder from this list only makes the program forget the path; <b>no data is deleted</b> from the disk.',
  'The program <b>writes no files</b> to the disk: no cache, no JSON files. Data read from a period stays in memory and is gone when the program closes (so opening a period takes about 10 s each time). Settings (image folders, symbols, colours, channel names, feature names, the list above) are kept in the Windows Registry of the user account: <span class="mono">HKEY_CURRENT_USER\\Software\\FS5D_Viewer</span>.',
  'Open a single <span class="mono">.bin</span> file (the 6-channel images of one defect, for example a file exported from the plant DataViewer) without it having to be in an image folder or belong to the open period. The result is shown in the <b>Mosaic view</b> tab, right-hand panel; if the defect is in the open period it is also selected on the map.',
];

// "<number> <noun>" -> English (numbers may be 1.234,5 or 1,234.5)
const COUNT_RULES = [
  [/([\d][\d.,]*) khác 0/gu, '$1 non-zero'], [/([\d][\d.,]*) giá trị/gu, '$1 values'], [/([\d][\d.,]*) lỗi/gu, '$1 defects'],
  [/([\d][\d.,]*) dòng/gu, '$1 rows'], [/([\d][\d.,]*) cột/gu, '$1 columns'], [/([\d][\d.,]*) điểm/gu, '$1 points'],
  [/([\d][\d.,]*) tên/gu, '$1 names'], [/([\d][\d.,]*) kênh/gu, '$1 channels'],
  [/^Xóa danh sách "(.*)"\?$/u, 'Delete the list "$1"?'], [/— số (\d+) /gu, '— no. $1 '],
  [/(?<![\p{L}])Kênh (\d+)/gu, 'Channel $1'],
];

// Vietnamese letters only (× ÷ sit inside À-ỹ but are not letters)
const VN_RE = /[À-ÖØ-öø-ỹđĐ]/u;
const norm = s => s.replace(/\s+/g, ' ').trim();
const escRe = s => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
// phrases used inside longer text: longest first; very short words only match exactly
const PHRASES = Object.entries(DICT).filter(([k]) => k.length >= 6)
  .sort((a, b) => b[0].length - a[0].length)
  .map(([k, v]) => [new RegExp('(?<![\\p{L}\\p{N}])' + escRe(k) + '(?![\\p{L}\\p{N}])', 'gu'), v]);
const _cache = new Map();

function trText(s) {
  const k = norm(s);
  if (!k || !VN_RE.test(k)) return null;
  let v = _cache.get(k);
  if (v === undefined) {
    v = DICT[k];
    if (v == null) {
      let t = k;
      for (const [re, r] of COUNT_RULES) t = t.replace(re, r);
      for (const [re, r] of PHRASES) if (VN_RE.test(t)) t = t.replace(re, r); else break;
      v = t !== k ? t : null;
    }
    _cache.set(k, v);
  }
  if (v == null) return null;
  return s.match(/^\s*/)[0] + v + s.match(/\s*$/)[0];
}

let LANG = 'vi';
try { LANG = localStorage.getItem('fs5d_lang') === 'en' ? 'en' : 'vi'; } catch (e) {}
const T = s => (LANG === 'en' ? (trText(s) ?? s) : s);
const NUMLOC = () => (LANG === 'en' ? 'en-US' : 'vi-VN');          // 1,234.5 / 1.234,5
const DTLOC = () => (LANG === 'en' ? 'en-GB' : 'vi-VN');           // dd/mm/yyyy, 24 h

// ---- DOM translation (text nodes + title/placeholder), reversible
const SKIP = new Set(['SCRIPT', 'STYLE', 'TEXTAREA']);
function skipNode(el) { return !el || SKIP.has(el.nodeName) || (el.closest && el.closest('.mono,.notr,#langsw')); }
function translateTree(root) {
  if (!root) return;
  if (root.nodeType === 3) { translateTextNode(root); return; }
  if (root.nodeType !== 1 || skipNode(root)) return;
  const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = w.nextNode(); n; n = w.nextNode()) translateTextNode(n);
  const els = [root, ...root.querySelectorAll('[title],[placeholder]')];
  for (const el of els) for (const a of ['title', 'placeholder']) {
    const v = el.getAttribute && el.getAttribute(a);
    if (!v || (el.__viAttr && el.__viAttr[a + '_en'] === v)) continue;
    const t = trText(v);
    if (t != null) { el.__viAttr = el.__viAttr || {}; el.__viAttr[a] = v; el.__viAttr[a + '_en'] = t; el.setAttribute(a, t); }
  }
}
function translateTextNode(n) {
  if (n.__en === n.nodeValue || skipNode(n.parentElement)) return;
  const t = trText(n.nodeValue);
  if (t != null) { n.__vi = n.nodeValue; n.__en = t; n.nodeValue = t; }
}
function restoreTree(root) {
  const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = w.nextNode(); n; n = w.nextNode()) if (n.__vi != null && n.nodeValue === n.__en) { n.nodeValue = n.__vi; n.__en = null; }
  for (const el of root.querySelectorAll('*')) if (el.__viAttr) {
    for (const a of ['title', 'placeholder']) if (el.__viAttr[a] != null && el.getAttribute(a) === el.__viAttr[a + '_en']) el.setAttribute(a, el.__viAttr[a]);
    el.__viAttr = null;
  }
}
function applyHelp() {
  const ps = document.querySelectorAll('#pg-set p.muted');
  if (ps.length !== SETTINGS_HELP_EN.length) { console.warn('i18n: settings help paragraphs', ps.length); return; }
  ps.forEach((p, i) => {
    if (LANG === 'en') { if (p.__vi == null) p.__vi = p.innerHTML; p.innerHTML = SETTINGS_HELP_EN[i]; p.classList.add('notr'); }
    else if (p.__vi != null) { p.innerHTML = p.__vi; p.__vi = null; p.classList.remove('notr'); }
  });
}
const _obs = new MutationObserver(muts => {
  if (LANG !== 'en') return;
  for (const m of muts) for (const n of m.addedNodes) translateTree(n);
});
function setLang(l) {
  LANG = l === 'en' ? 'en' : 'vi';
  try { localStorage.setItem('fs5d_lang', LANG); } catch (e) {}
  document.documentElement.lang = LANG === 'en' ? 'en' : 'vi';
  _cache.clear();
  applyHelp();
  if (LANG === 'en') { translateTree(document.body); _obs.observe(document.body, { childList: true, subtree: true }); }
  else { _obs.disconnect(); restoreTree(document.body); }
  document.querySelectorAll('#langsw button').forEach(b => b.classList.toggle('on', b.dataset.l === LANG));
  if (typeof window.onLangChange === 'function') window.onLangChange();
}
