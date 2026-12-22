[English](README.md) | **Tiếng Việt**

# FS5D Data Viewer

Chương trình đọc trực tiếp dữ liệu period của máy quét ISRA FS5D (thư mục `fs5d_YYYYMMDD_HHMM` hoặc file pack
`*.db.fs5d.zip`) và ảnh lỗi (`.bin` / `.bmp`). **Không cần cài MySQL**, dữ liệu chỉ được đọc, không bị sửa.

Bản chính là **bản Rust + egui** trong thư mục [`rust/`](rust/) (một file `.exe`, không cần cài đặt). Bản Python cũ
(giao diện web) vẫn nằm ở thư mục gốc để tham khảo, xem [cuối trang](#bản-python-cũ).

Giao diện song ngữ (nút **EN | VN**); tài liệu này dùng nhãn tiếng Việt của giao diện.

## Tải và chạy

1. Trên GitHub mở **Releases**, tải `FS5D_Viewer-rust-windows.exe` (Linux: `FS5D_Viewer-rust-linux`).
2. Bấm đúp là chạy: không installer, không Python, không WebView2. Có thể truyền thư mục period làm tham số:
   ```powershell
   .\FS5D_Viewer-rust-windows.exe "\\server\MySQL\data\fs5d_20261119_0524"
   ```
3. Lần đầu chưa có period: vào **Cài đặt** → mở một period, một thư mục cha (tìm sâu 3 cấp) hoặc một file pack.

Bản build thử của một nhánh: **Actions** → **Build FS5D_Viewer (Rust)** → **Run workflow** → tải *Artifacts*
`FS5D_Viewer-windows`. Mỗi **Release** được build và đính kèm exe tự động.

## Các tab

| Tab | Chức năng |
|---|---|
| **Bản đồ lỗi** | Toàn bộ lỗi trên băng kính (Y = thời gian hoặc chiều dài, X = CW), mép băng gross/net, dao cắt dọc / ngang. Bộ lọc Type, Class, camera, tấm kính (tấm 1, 2, 3… / ngoài tấm), kích thước, thời gian; lọc nâng cao Type × Class có preset. **Con lăn chuột = kéo lên/xuống**, Shift + con lăn = kéo ngang, **Alt + con lăn = zoom** theo chiều dài, Alt + Shift + con lăn = zoom theo bề ngang; Phóng to / Kéo / Quay lại / Toàn bộ. Tuỳ chọn **Mã tấm kính** (`<lần cắt>-<tấm>`, ví dụ `0412-1`, tấm 1 = tấm bên trái) hiện trong từng tấm, trong tooltip, trong Danh sách ảnh và trong file CSV xuất ra. Khi bật Mã tấm kính, file CSV còn có vị trí lỗi trong tấm thật: **Down_mm** (từ dao cắt ngang đầu tấm, dao phía trên trên bản đồ), **Cross_Seq_mm** (từ dao cắt dọc ngoài cùng bên phải trên bản đồ, liên tục qua mọi tấm), **Cross_Scanner_mm** (ngược hướng: từ dao cắt dọc ngoài cùng bên trái trên bản đồ, liên tục qua mọi tấm) và **Cross_ERS_mm** (từ mép phải của chính tấm chứa lỗi); các vị trí này không hiện trong chương trình. Khung **Chi tiết lỗi** (ảnh 6 kênh, 65 trường, 564 đặc trưng, xuất CSV / .bin) giữ đúng chiều rộng bạn kéo và nhớ cho lần sau; danh sách lỗi trong vùng xem |
| **Danh sách ảnh** | Lưới ảnh của các lỗi đã lọc, một kênh hoặc cả 6, tăng tương phản, phím mũi tên, PageUp/PageDown, Home/End; double-click mở cửa sổ lỗi |
| **Thống kê** | Panel bộ lọc giống bản đồ (Type, Class, camera, tấm kính, kích thước, giờ bắt đầu / kết thúc). KPI, lỗi theo thời gian nhóm theo Type (mỗi loại lỗi một cột riêng) hoặc Class, khoảng 10 phút … 8 giờ bắt đầu từ giờ chẵn, hoặc cả period. Chế độ **Số lượng** hoặc **Mật độ** (lỗi / N m², tự chọn N và số lẻ); diện tích = chiều dài băng × bề rộng net, hoặc × bề rộng các tấm đang chọn khi lọc theo tấm. Bảng số liệu theo từng khoảng (kèm chiều dài m và diện tích m²) copy được sang Excel, phân bố theo CW, bản đồ nhiệt vị trí lỗi trong tấm thật (tất cả tấm hoặc một tấm; ngang = Cross (ERS) theo % bề rộng tấm, dọc = Down theo % chiều dài tấm, nên tấm 2016 / 2018 / 1202 được gộp chung), ma trận Type × Class |
| **Profile** | Các bảng `profile_*` (Optic Fineline, Zebra, Automotive, Degree Zebra), đồ thị theo CW, xu hướng Mean với dải Min…Max; chỉnh được scale trục Y (Auto, bỏ ngoại lai, nhập tay; Alt + con lăn để zoom, kéo để dời, nhấp đúp về Auto) |
| **Bảng dữ liệu** | Mọi bảng của period, phân trang, lọc theo cột (chứa, =, !=, >, <, >=, <=), xem BLOB, xuất CSV |
| **Library** | *Admin.* Thư viện lỗi: chọn lỗi trong lưới ảnh và thả vào target type (kéo, bấm, hoặc phím 1–9, 0, a–k). Mỗi lần thả được chép ngay vào thư mục thư viện nên vẫn dùng được khi dữ liệu period đã xoá. Ctrl/Shift + bấm, phím mũi tên, PageUp/PageDown, Home/End, Delete xoá (Enter hoặc Delete để xác nhận), Ctrl+Z hoàn tác. Target type theo danh sách Toolkit hoặc nạp recipe (.xml). Xuất danh sách lỗi kèm đặc trưng (.csv), nhập drop của ISRA Toolkit (drop.csv + .bin). **AI đề xuất** type: xem [bên dưới](#ai-đề-xuất-type) |
| **Classification** | *Admin.* Decision Tree giống ISRA Toolkit (cùng dữ liệu cho cùng cây): Split / Prune / Go, giới hạn, ma trận nhầm lẫn, báo cáo .xlsx. **Write to recipe…** ghi rule của các lá vào recipe type-classification (.xml) với phép so sánh nghiêm ngặt Greater than / Less than như scanner (nhánh `<` / `>`, feature bị chặn hai phía thành hai điều kiện, không dùng In Range), xuất ra file mới, không sửa file gốc. **Simulate recipe…** xem [bên dưới](#simulate-recipe) |
| **Cut simulation** | *Admin (cấp cao nhất).* Cắt lại các lỗi đã lọc của period theo kích thước tấm giả định (ví dụ dài 2016 hoặc SQC 1202 mm, rộng tuỳ ý) và sơ đồ dao: số tấm (hoặc tự lấy số tấm vừa băng net), độ lệch cụm dao, vị trí dao cắt ngang đầu tiên; hoặc lấy theo dao thật của period. Bảng theo làn (số tấm, số lỗi, lỗi/tấm, % tấm sạch), biểu đồ số tấm theo số lỗi, bản đồ nhiệt vị trí lỗi trong tấm, vẽ dao ảo lên Bản đồ lỗi. Xuất CSV theo từng lỗi (mã tấm, vị trí X / Y trong tấm) và theo từng tấm (số lỗi theo Type). Chỉ tính các tấm nguyên |
| **Cài đặt** | Mở period / thư mục cha / file pack, thư mục ảnh, tên kênh ảnh, ký hiệu và màu class, danh sách tên đặc trưng, bộ nhớ |

Nút **EN | VN** đổi ngôn ngữ (tab Library, Classification và Simulate chỉ có tiếng Anh). Nút ☀/🌙 đổi nền sáng / tối.
**Đóng gói (Export pack)…** ở góc phải, xem [File pack](#file-pack).
**Trợ giúp → Giới thiệu** hiện phiên bản và thông tin liên hệ tác giả (email, homepage) để góp ý, đề xuất cải tiến.

## Đăng nhập Admin

Nút **🔒 Admin** trên thanh trên cùng. Tên đăng nhập `QA`; mật khẩu **không cố định**: cửa sổ hiện một mã 10 ký tự
ngẫu nhiên và mật khẩu được suy ra từ mã đó theo quy tắc của bộ phận QA (quy tắc trong `rust/src/login.rs`).
Mã mới mỗi lần mở cửa sổ và sau mỗi lần nhập sai; sai 5 lần liên tiếp thì khoá 60 giây.

Chỉ Admin dùng được tab Library, Classification, target type trong cửa sổ lỗi và các mục Cài đặt: tên kênh ảnh,
ký hiệu / màu class / type hiện khi mở, danh sách tên đặc trưng (tab bị ẩn, mục bị làm mờ). Đăng nhập kéo dài tới
khi Đăng xuất hoặc tắt chương trình. Đây là rào chắn cho người dùng thông thường, không phải bảo mật mạnh: muốn bảo
vệ thư viện thật sự, đặt quyền ghi thư mục thư viện cho nhóm QA trên Windows.

## Simulate recipe

Tab Classification → **Simulate recipe…**: chạy type rule của một recipe (.xml, hoặc recipe đang sửa trong Write to
recipe kể cả thay đổi chưa xuất) trên các lỗi của thư viện, **cho kết quả giống FS5D_Simulator** (kiểm chứng
664/664 lỗi với recipe V3.4). Không còn phải qua ISRA Toolkit → Excel → phần mềm simulation.

- **Data** (khung trái tab Classification): **Library** hoặc **CSV file…**, tức file danh sách lỗi CSV như **Xuất CSV**
  của Danh sách ảnh, **Defect list with features** của Library hoặc CSV của ISRA DataViewer. Decision tree và Simulate
  sẽ dùng các lỗi trong file (không có ảnh; target type lấy từ cột `Target type`, nếu không có thì lấy loại scanner
  đã phân, nên Simulate cho thấy recipe thay đổi gì so với scanner). **Reload** đọc lại file.
  Có thể chọn nhiều file cùng lúc (Ctrl/Shift): các file được ghép, lỗi trùng Defect UUID bị bỏ, khung trái báo có tìm
  thấy Type Name / Target type / Feature Set UUID không. Nên dùng cách này thay vì ghép bằng Excel / Power Query (có
  thể đổi dấu thập phân, làm rỗng cột).
- Màn hình chiếm hết tab, **← Decision tree** để quay lại (kết quả được giữ).
- Ô **Classification Rate**: > 95 % xanh đậm, > 90 % xanh nhạt, > 80 % vàng, còn lại đỏ.
- **Classification Statistics**: ma trận result × target như Dr. Schenk PHC (đánh số class, ô đúng xanh, ô sai vàng,
  Σ, Purity, Accuracy, Unspecified). Bấm một ô để xem đúng các lỗi đó.
- **Defect List** / **Mosaic View**: bộ lọc Target class, Result class, Only wrong, **Suspect** (target khác cả type
  của máy quét lẫn kết quả recipe: dấu hiệu thả nhầm), Find. Dòng / ô sai tô đỏ. Mosaic chọn một kênh hoặc cả 6,
  double-click mở 6 ảnh.
- **Sửa thả nhầm ngay tại chỗ**: chọn lỗi (Ctrl / Shift để chọn thêm) → **Set target type** hoặc phím 1–9, 0, a–k,
  **Remove from library** (Delete), **Undo** (Ctrl+Z), **Show in Library**. Thư viện được lưu ngay và mô phỏng tự
  chạy lại.
- **Checks** (số đặc trưng trong recipe có trỏ đúng giá trị không), dùng khi đưa sang nhà máy khác:
  1. tự động mỗi lần chạy (feature set có trong recipe, số giá trị, trường Side/Bank/Area có đủ);
  2. nạp danh sách số đặc trưng của Toolkit (tự tính độ lệch, báo tên bị dời hay chỉ đổi nhãn);
  3. so **theo giá trị** với file Excel Toolkit xuất ra của cùng các lỗi (ghép theo Defect UUID); đạt thì bố cục được
     lưu là đã xác nhận;

  và **Compare with FS5D_Simulator result** để so đầu-cuối.
- **Export .xlsx**: sheet Output (từng lỗi), Statistics (ma trận) và Run Info.

## Thư mục thư viện lỗi

`library.json` (tên, mô tả, target types, một bản ghi mỗi lỗi), `drop.csv` (định dạng "Save drop" của ISRA Toolkit),
và mỗi target type một thư mục con chứa `<thời gian>_<UUID>.bin` (ảnh 6 kênh + đặc trưng; dựng từ `.bmp` nếu máy quét
lưu `.bmp`) và `<thời gian>_<UUID>.json` (bản ghi lỗi + giá trị đặc trưng). ISRA Toolkit mở được thư mục này
(Open folder…, rồi Load drop… `drop.csv`).

## AI đề xuất type

Tab Library đề xuất target type của từng lỗi từ 6 ảnh của nó, bằng một model phân loại ảnh huấn luyện từ thư viện
lỗi. Tab Library chỉ có tiếng Anh nên dưới đây dùng nhãn tiếng Anh. Có hai bản, kết quả như nhau:

- `FS5D_Viewer-rust-windows.exe`: model chạy bằng CPU (không cần cài gì thêm), trên mọi nhân trừ một; khoảng 20 ms mỗi
  lỗi trên CPU laptop 15 W (30.000 lỗi trong 10 phút).
- `FS5D_Viewer-rust-windows-gpu.zip`: `FS5D_Viewer_GPU.exe` + `DirectML.dll`, để hai file chung một thư mục. Model chạy
  bằng card đồ hoạ qua DirectML (mọi GPU DirectX 12: Intel, AMD, NVIDIA, kể cả card onboard), hoặc bằng CPU với ONNX
  Runtime khi không có GPU. Khung Drop ghi nơi model chạy bên cạnh tên model.
  Khi nạp model, chương trình so kết quả của GPU với CPU trên vài ảnh thử. Một số card đồ hoạ tích hợp của Intel chỉ
  tính đúng ảnh đầu tiên của mỗi lô: các card này chạy từng ảnh một (`GPU (DirectML, 1 at a time)`, kết quả giống CPU).
  GPU vẫn sai thì không được dùng (`CPU (ONNX Runtime; the GPU gave wrong results)`).
  Tốc độ trên laptop Core Ultra 5 135U dùng card đồ hoạ tích hợp Intel (từng ảnh một): 10.000 lỗi trong chưa tới
  1 phút, khoảng 6 ms mỗi lỗi, nhanh gấp ba lần bản CPU trên cùng laptop.
- `FS5D_Viewer-rust-linux-gpu.tar.gz`: bản Linux dùng card đồ hoạ (gồm chương trình và `libwebgpu_dawn.so`, để
  chung một thư mục). Model chạy bằng ONNX Runtime WebGPU (Dawn trên Vulkan:
  NVIDIA, AMD hoặc Intel, chỉ cần driver card đồ hoạ có hỗ trợ Vulkan, kiểm tra bằng `vulkaninfo`), hoặc bằng CPU với
  ONNX Runtime khi không có GPU Vulkan dùng được. Các kiểm tra giống bản Windows (so kết quả với CPU, giữ bên nhanh
  hơn giữa GPU và CPU); khung Drop ghi `GPU (WebGPU)` hoặc `CPU (ONNX Runtime ...)` và tốc độ (ảnh/giây).
  Cần glibc 2.38 trở lên (Ubuntu 24.04, Debian 13, Fedora 39 trở lên; kiểm tra bằng `ldd --version`).
  `FS5D_Viewer-rust-linux` vẫn là bản CPU và chạy được cả trên hệ cũ hơn (Ubuntu 22.04).

- **Model…** (dòng AI của khung Drop): chọn thư mục model có `defect_model.onnx` và `model.json` (danh sách type,
  ngưỡng tin cậy của từng type, các chỉ số khi huấn luyện). Chương trình nhớ thư mục này.
- **AI suggest**: chạy model trên các lỗi đang chọn, hoặc tất cả lỗi đang hiện nếu không chọn lỗi nào (chỉ các lỗi
  chưa chạy; Cancel để dừng). Mỗi ô ảnh có nhãn ở góc trên bên phải: màu tím **AI Void 97%** khi xác suất đạt ngưỡng
  của type đó, màu xám **AI ? Dirt 55%** khi chưa chắc chắn. Type nào khi huấn luyện không đạt được precision mục tiêu
  thì luôn là chưa chắc chắn. Ảnh được đọc bằng 8 luồng song song (số luồng nhanh nhất đã đo trên ổ mạng 100 Mbps; nhiều hơn thì chậm hơn) trong lúc model chạy, và cuối dòng trạng thái có tốc
  độ: số lỗi mỗi giây và tỉ lệ thời gian model phải chờ đọc ảnh (tỉ lệ cao nghĩa là việc đọc ảnh đang chậm, ví dụ ổ
  mạng chậm; khi đó dùng gói đã tải về sẽ nhanh hơn).
- Bộ lọc **AI** phía trên lưới ảnh: Suggested (đạt ngưỡng), Uncertain, Not run yet, No usable image, Suggests another
  type than the library (khác target type trong thư viện), Suggests *type*, Uncertain *type* (chưa chắc, nghiêng về type đó; ở tab Danh sách
  ảnh ghi là **Chưa chắc** *type*).
- **Accept suggestions** (chỉ với period đang mở): thả các lỗi đang chọn (hoặc tất cả lỗi đang hiện) có đề xuất đạt
  ngưỡng vào target type được đề xuất, mỗi type một lần thả (Ctrl+Z hoàn tác từng lần). Lỗi đã có trong thư viện không
  bị thay đổi, và type của model không có trong danh sách target type của thư viện thì không được dùng (khung Drop có
  cảnh báo).
- Mỗi lỗi được thêm vào thư viện khi đã có đề xuất sẽ lưu đề xuất đó trong `library.json`: `ai_model` (tên thư mục
  model), `ai_type`, `ai_conf`. Nhờ vậy về sau biết model nào đề xuất gì, và người dùng đã sửa bao nhiêu lần.

Model được tạo bằng bộ script huấn luyện trong repository riêng
[FS5D-AI-Training](https://github.com/seekeriama/FS5D-AI-Training) (Python + PyTorch): đọc các thư mục thư viện, kiểm tra
model trên các period nó chưa thấy, chọn ngưỡng và xuất ra thư mục model nói trên.

## File pack

**Đóng gói (Export pack)…** ghi file ZIP thường mà chương trình đọc tại chỗ, không giải nén:

- `<period>.db.fs5d.zip`: file MySQL của một period, không nén (đọc bảng ở vị trí bất kỳ).
- `<period>.img_YYYYMMDD_HHh.fs5d.zip` (ảnh của các lỗi trong period) hoặc `DefectImages_YYYYMMDD_HHh.fs5d.zip`
  (theo khoảng thời gian): một giờ của DefectImages, mỗi ảnh nén riêng (khoảng một nửa dung lượng).

Mở `.db.fs5d.zip` (Cài đặt → mở file pack, hoặc đặt trong thư mục dữ liệu). Pack ảnh cùng thư mục, trong thư mục ảnh
đã khai báo hoặc bên cạnh được dùng tự động. Tốc độ đọc nguồn có giới hạn (mặc định 20 MB/s) để không làm nghẽn mạng
máy quét; có tạm dừng, tiếp tục, huỷ. Dòng lệnh:

```powershell
.\FS5D_Viewer.exe --pack --out D:\packs --period \\scanner\MySQL\data\fs5d_20261119_0524 --db --images \\scanner\DefectImages --mbps 20
.\FS5D_Viewer.exe --pack --out D:\packs --images \\scanner\DefectImages --from "2026-11-19 05:46" --to "2026-11-19 17:46" --hours 5,6
```

## Cách đọc dữ liệu và bộ nhớ

- **Không tải cả period vào bộ nhớ.** Khi mở, chương trình đọc nền một lượt bảng `defect` (chỉ ~10 cột cần cho bản đồ,
  khoảng 30 byte mỗi lỗi: ~20–30 MB cho 700.000 lỗi), mép băng / dao cắt, và dựng chỉ mục `defectimage`. Chi tiết
  một lỗi, đặc trưng (`defectdata`), ảnh, profile, các bảng khác được đọc từ đĩa khi cần, qua một cửa sổ đọc nhỏ.
- **Ổ mạng:** mở period, đọc tóm tắt bảng và quét danh sách period đều chạy nền (cửa sổ không bị "Not responding").
  Danh sách period nhận diện theo tên (`fs5d_*`, `*.db.fs5d.zip`) và chỉ quét lại khi đổi thư mục dữ liệu.
- **Không ghi file tạm, không cache.** Thiết lập lưu trong Registry `HKCU\Software\FS5D_Viewer` (Linux:
  `~/.config/fs5d_viewer/settings.json`), dùng chung với bản Python. Xoá hết thiết lập:
  ```powershell
  reg delete HKCU\Software\FS5D_Viewer /f
  ```
- File dữ liệu hỏng hoặc bị cắt ngắn (MyISAM, `.bin`, BMP) chỉ báo lỗi, không làm tắt chương trình.

## Định dạng dữ liệu (đã giải mã)

| File | Ý nghĩa |
|---|---|
| `*.frm` | Cấu trúc bảng MySQL 5.0.44 (tên cột, kiểu, vị trí trong bản ghi) |
| `*.MYD` | Dữ liệu MyISAM: *Fixed* (defect, defecttotals, …) hoặc *Dynamic* (defectimage, defectdata, profile_*, …) |
| `*.MYI` | Chỉ mục MyISAM: đọc header để lấy số dòng và cách nén từng cột |

Bảng chính: `defect` (loại, class, vị trí CW/DW, kích thước), `defectimage` (đường dẫn ảnh trên máy quét),
`defectdata` (đặc trưng), `profile_*`, `webposition` (mép băng, dao cắt dọc), `webevent` (dao cắt ngang = loại 11),
`defecttotals`, `defectzonetotals`, `webdatatotals`. Bộ đọc: `rust/src/myisam.rs`.

**Ảnh lỗi không nằm trong database**: `defectimage` chỉ lưu đường dẫn kiểu
`e:\DefectImages\2025\07\9\11\53\{GUID}_<DefectId>.bmp`. Chép thư mục `DefectImages` và khai báo trong Cài đặt
(hoặc đặt cạnh thư mục period); chương trình tìm ảnh theo GUID trong tên file nên không cần giữ nguyên cây thư mục.

**File `.bin` (6 kênh)**, `rust/src/defectbin.rs`: 0x5F byte đầu giống bản ghi `defectimage` (Bank, Camera, vị trí
pixel, Scale, UUID, thời gian OLE, kích thước), tiếp theo 6 ảnh 8-bit nối tiếp (mỗi kênh `LinePitch × SizeY` byte),
cuối file là khối đặc trưng + bản ghi lỗi. Khối đặc trưng (cũng là `defectdata.FeatureSetData`):
"FS5D-ImageBlobber" = 564 giá trị cho lỗi có ảnh, "Profile Data" = 136 giá trị cho lỗi optic; chỉ có số, không có
tên. **Số đặc trưng trong recipe / Toolkit = vị trí trong khối + 19** (số 0–18 là trường của bảng `defect`).
Thứ tự kênh: **1 Optic · 2 TBF · 3 TDF · 4 RBF · 5 Faint · 6 TBF-Raw** (sửa được trong Cài đặt).

### Đã kiểm chứng

- 664 file `.bin` của T4 (633 lỗi) đọc bằng chương trình: **564/564 đặc trưng khớp giá trị** với cột cùng tên
  trong file Excel ISRA Toolkit xuất ra. Danh sách số của Toolkit: 551/551 tên đúng độ lệch 19; UF34–UF46 chỉ khác nhãn.
- Simulate recipe V3.4 trên 664 lỗi T4: **664/664 trùng** type và danh sách rule set khớp của FS5D_Simulator.
- CSV xuất từ DataViewer nhà máy và `.bin` của cùng lỗi: 564/564 giá trị khớp theo thứ tự; `defectdata` giống `.bin`.
- Ảnh `.bmp` trong DefectImages tách 6 kênh giống từng điểm ảnh với `.bin`.

## Build từ mã nguồn

```powershell
cd rust
cargo build --release
```

Chương trình ở `rust/target/release/FS5D_Viewer.exe`. Dùng toolchain Rust **MSVC** (mặc định của `rustup` trên
Windows, kèm Visual Studio C++ build tools và Windows SDK), giống workflow GitHub Actions. Toolchain **GNU** cần thêm
MinGW (`dlltool`, `as`) để link. Tuỳ chọn để thử nghiệm và dòng lệnh khác: xem [`rust/README.md`](rust/README.md).

## Bản Python cũ

`fs5d_viewer.py` (giao diện web, `myisam.py`, `defectbin.py`, `defectcsv.py`, thư mục `static/`) là bản đầu tiên,
không còn phát triển. Chạy bằng `python fs5d_viewer.py "<thư mục period>"` (Python 3.8+), đóng gói bằng
`build_exe.bat`. Workflow `build-exe.yml` không còn build bản này khi tạo Release (release chỉ kèm exe Rust).
Giao diện web của bản này cũng song ngữ: chữ tiếng Việt trong `static/index.html` là khoá của từ điển trong
`static/i18n.js`, nơi chứa bản dịch tiếng Anh.

## Giấy phép

Copyright (c) 2026 seekeriama.

FS5D Data Viewer dùng **giấy phép kép (dual licensing)**:

- **Mã nguồn mở: [GNU GPL v3.0](LICENSE)** (GPL-3.0-only). Ai cũng được dùng miễn phí, kể cả dùng trong sản xuất
  ở công ty, được sửa và chia sẻ. Ai phân phối chương trình hoặc bản đã sửa phải công bố toàn bộ mã nguồn theo đúng
  GPL v3.0 và giữ thông tin bản quyền: không được đóng mã lại để bán như phần mềm độc quyền.
- **Giấy phép thương mại**: muốn dùng mã trong sản phẩm đóng (closed source), hoặc cần điều khoản khác GPL, liên hệ
  tác giả qua kutnt@duck.com.

Chỉ nhận đóng góp code khi người đóng góp đồng ý cho tác giả phát hành cả theo giấy phép thương mại, để giữ được
giấy phép kép.
