"""
FS5D Data Viewer (legacy Python version) - reads the MySQL (MyISAM) data folder of an ISRA FS5D scanner directly.

Run:  python fs5d_viewer.py ["path to a fs5d_YYYYMMDD_HHMM folder"] [--port 8765] [--no-browser]
      or FS5D_Viewer.exe (packaged build, no Python needed).
No MySQL server and no third-party libraries needed. Data is only read, never modified.
The program writes NO files to disk: settings live in the Windows Registry (HKCU\\Software\\FS5D_Viewer),
and all data read stays in memory.
"""
import os, sys, json, struct, threading, time, datetime, csv, io, gzip, argparse, urllib.parse
import webbrowser, traceback, math, array
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler

FROZEN = getattr(sys, 'frozen', False)                       # running as the packaged .exe
HERE = os.path.dirname(os.path.abspath(__file__))
RES = getattr(sys, '_MEIPASS', HERE)                         # where static/ is (inside the .exe when packaged)
EXE_DIR = os.path.dirname(os.path.abspath(sys.executable)) if FROZEN else HERE
# built with --noconsole: there is no console window, so sys.stdout/stderr are None.
# Then the program shuts itself down when the browser page is closed (no window to close),
# or from the "Thoát" (Quit) button on the page.
NOCONSOLE = sys.stdout is None or sys.stderr is None


def _pick_main(argv):
    """`--pick kind start title`: show a native Windows folder/file dialog and print the chosen path (UTF-8).
    The server runs this in a separate process (the .exe itself, or python + this file)."""
    import tkinter as tk
    from tkinter import filedialog
    kind, start, title = (argv + ['folder', '', ''])[:3]
    r = tk.Tk(); r.withdraw(); r.attributes('-topmost', True); r.update()
    if kind == 'bin':
        p = filedialog.askopenfilename(parent=r, initialdir=start or None, title=title,
                                       filetypes=[('FS5D defect image', '*.bin'), ('All files', '*.*')])
    else:
        p = filedialog.askdirectory(parent=r, initialdir=start or None, title=title, mustexist=True)
    r.destroy()
    data = (p or '').encode('utf-8')
    if sys.stdout is not None:
        sys.stdout.buffer.write(data); sys.stdout.flush()
    else:                                       # --noconsole build: write straight to the pipe the server gave us
        try:
            os.write(1, data)
        except OSError:
            pass


if __name__ == '__main__' and len(sys.argv) > 1 and sys.argv[1] == '--pick':
    _pick_main(sys.argv[2:])
    sys.exit(0)

if NOCONSOLE:                                   # print()/traceback must not crash without a console
    sys.stdout = sys.stdout or open(os.devnull, 'w')
    sys.stderr = sys.stderr or open(os.devnull, 'w')

sys.path.insert(0, HERE)
import myisam
import defectbin
import defectcsv
import re
from collections import OrderedDict
import gc


# ---------------------------------------------------------------- memory
# The .MYD tables are read through mmap: every page that was read once stays in this process's
# working set, so Task Manager shows the program using as much RAM as the table files are big.
# Those pages are only a file cache: trimming the working set gives them back to Windows
# (nothing is lost, they are re-read from disk when needed again).
def trim_memory():
    gc.collect()
    if os.name != 'nt':
        return
    try:
        import ctypes
        k32 = ctypes.windll.kernel32
        h = k32.GetCurrentProcess()
        try:
            ctypes.windll.psapi.EmptyWorkingSet(h)
        except Exception:
            k32.SetProcessWorkingSetSize(h, ctypes.c_size_t(-1), ctypes.c_size_t(-1))
    except Exception:
        pass


def process_memory():
    """(working set, private bytes) of this process in bytes, or None."""
    if os.name != 'nt':
        try:
            import resource
            return (resource.getrusage(resource.RUSAGE_SELF).ru_maxrss * 1024, None)
        except Exception:
            return None
    try:
        import ctypes
        from ctypes import wintypes

        class PMC(ctypes.Structure):
            _fields_ = [('cb', wintypes.DWORD), ('PageFaultCount', wintypes.DWORD),
                        ('PeakWorkingSetSize', ctypes.c_size_t), ('WorkingSetSize', ctypes.c_size_t),
                        ('QuotaPeakPagedPoolUsage', ctypes.c_size_t), ('QuotaPagedPoolUsage', ctypes.c_size_t),
                        ('QuotaPeakNonPagedPoolUsage', ctypes.c_size_t), ('QuotaNonPagedPoolUsage', ctypes.c_size_t),
                        ('PagefileUsage', ctypes.c_size_t), ('PeakPagefileUsage', ctypes.c_size_t),
                        ('PrivateUsage', ctypes.c_size_t)]
        c = PMC(); c.cb = ctypes.sizeof(c)
        if ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.windll.kernel32.GetCurrentProcess(), ctypes.byref(c), c.cb):
            return (c.WorkingSetSize, c.PrivateUsage)
    except Exception:
        pass
    return None


LAST_API = [time.time()]


def _idle_trimmer():
    """Give the file-cache pages back after every burst of work (once the program has been idle 15 s)."""
    trimmed_at = 0.0
    while True:
        time.sleep(5)
        last = LAST_API[0]
        if last > trimmed_at and time.time() - last > 15:
            trim_memory()
            trimmed_at = time.time()

# ---------------------------------------------------------------- settings: Windows Registry, no files
REG_KEY = os.environ.get('FS5D_VIEWER_REGKEY') or r'Software\FS5D_Viewer'     # env override: tests only
OLD_SETTINGS_JSON = os.path.join(os.environ.get('LOCALAPPDATA') or os.path.expanduser('~'), 'FS5D_Viewer', 'settings.json')
_SETTINGS_LOCK = threading.Lock()


def load_settings():
    """One registry value per setting (text). Earlier versions kept settings.json: it is read once (never
    written) and copied into the registry."""
    s = {}
    try:
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, REG_KEY) as k:
            i = 0
            while True:
                try:
                    name, val, _ = winreg.EnumValue(k, i)
                except OSError:
                    break
                try:
                    s[name] = json.loads(val)
                except (TypeError, ValueError):
                    pass
                i += 1
    except (OSError, ImportError):
        pass
    if not s and os.path.isfile(OLD_SETTINGS_JSON):
        try:
            s = json.load(open(OLD_SETTINGS_JSON, encoding='utf8'))
            save_settings(s)
        except Exception:
            s = {}
    return s


def save_settings(s):
    try:
        import winreg
    except ImportError:
        return                                               # not Windows: keep settings in memory only
    with _SETTINGS_LOCK, winreg.CreateKey(winreg.HKEY_CURRENT_USER, REG_KEY) as k:
        old = []
        i = 0
        while True:
            try:
                old.append(winreg.EnumValue(k, i)[0])
            except OSError:
                break
            i += 1
        for name in old:
            if name not in s:
                winreg.DeleteValue(k, name)
        for name, val in s.items():
            winreg.SetValueEx(k, name, 0, winreg.REG_SZ, json.dumps(val, ensure_ascii=False))


SETTINGS = load_settings()


def dt_to_epoch(s):
    if not s or s.startswith('0000'):
        return 0.0
    return datetime.datetime(int(s[0:4]), int(s[5:7]), int(s[8:10]), int(s[11:13]),
                             int(s[14:16]), int(s[17:19])).timestamp()


def is_period_dir(p):
    try:
        return os.path.isfile(os.path.join(p, 'defect.frm'))
    except OSError:
        return False


def _guid_key(g):
    """'3fb93316-a20a-4c16-8c18-164b4cef43c6' -> 16 bytes (less than half the memory of the text)."""
    try:
        return bytes.fromhex((g or '').replace('-', '').strip('{}')) or None
    except ValueError:
        return None


class _GuidMap:
    """Read-only view of a {16-byte key: value} dict that is looked up with GUID text."""
    def __init__(self, m):
        self.m = m

    def get(self, g, default=None):
        k = _guid_key(g)
        return self.m.get(k, default) if k else default

    def __contains__(self, g):
        k = _guid_key(g)
        return bool(k) and k in self.m

    def __len__(self):
        return len(self.m)


class _RowIndex:
    """value -> list of rows, stored compactly (int for one row, array for several)."""
    def __init__(self, m):
        self.m = m

    def get(self, v, default=None):
        r = self.m.get(v)
        if r is None:
            return default
        return [r] if isinstance(r, int) else list(r)

    def __len__(self):
        return len(self.m)


class Period:
    """One fs5d_* database folder."""

    def __init__(self, folder):
        self.folder = os.path.abspath(folder)
        self.name = os.path.basename(self.folder)
        self.tables = {}
        self.lock = threading.Lock()
        self.defects_bin = None
        self.defects_meta = None
        self.defects_state = 'idle'
        self.defects_error = None
        self.indexes = {}           # (table, column) -> {value: [rows]}
        self.index_state = {}

    def close(self):
        """Free everything this period holds (tables, column data, indexes)."""
        with self.lock:
            for t in self.tables.values():
                try:
                    t.close()
                except Exception:
                    pass
            self.tables = {}
            self.indexes = {}
            self.defects_bin = None
        trim_memory()

    def table(self, name):
        with self.lock:
            t = self.tables.get(name)
            if t is None:
                if name not in myisam.list_tables(self.folder):
                    raise KeyError(name)
                t = myisam.Table(self.folder, name)
                self.tables[name] = t
            return t

    # ---------- defects (columnar, for the map) ----------
    def start_defects(self):
        with self.lock:
            if self.defects_state in ('loading', 'ready'):
                return
            self.defects_state = 'loading'
        threading.Thread(target=self._load_defects, daemon=True).start()

    def _load_defects(self):
        try:
            t = self.table('defect')
            names = ['DefectId', 'Time', 'TypeName', 'ClassName', 'MechanicalCenterCW', 'MechanicalCenterDW',
                     'UserSizeWidth', 'UserSizeLength', 'MechanicalArea', 'Camera', 'Side', 'Bank']
            ix = [t.col_index[n] for n in names]
            n = t.row_count()
            ids = array.array('i'); tt = array.array('d'); cw = array.array('f'); dw = array.array('d')
            w = array.array('f'); ln = array.array('f'); ar = array.array('f')
            ty = array.array('B'); cl = array.array('B'); cam = array.array('B'); side = array.array('B')
            types = {}
            classes = {}
            for i in range(n):
                r = t.row(i, columns=ix)
                ids.append(r[0] or 0)
                tt.append(dt_to_epoch(r[1]))
                tn = r[2] or ''
                k = types.get(tn)
                if k is None:
                    k = types[tn] = len(types)
                ty.append(k)
                c = r[3] or ''
                try:
                    cv = int(c)
                except ValueError:
                    cv = classes.setdefault(c, 200 + len(classes))
                cl.append(max(0, min(255, cv)))
                cw.append(r[4] or 0.0); dw.append(r[5] or 0.0)
                w.append(r[6] or 0.0); ln.append(r[7] or 0.0); ar.append(r[8] or 0.0)
                cam.append((r[9] or 0) & 255); side.append((r[10] or 0) & 255)
                if i % 20000 == 0:
                    self.defects_progress = i / max(1, n)
            t0 = min(x for x in tt if x > 0) if n else 0
            dw0 = min(dw) if n else 0
            trel = array.array('f', (x - t0 if x else 0 for x in tt))
            dwm = array.array('f', ((x - dw0) / 1000.0 for x in dw))
            # layout: int32 id, f32 t, f32 cw, f32 dw(m), f32 w, f32 l, f32 area, u8 type, u8 cls, u8 cam, u8 side
            blob = b''.join(a.tobytes() for a in (ids, trel, cw, dwm, w, ln, ar, ty, cl, cam, side))
            meta = dict(n=n, t0=t0, t0_str=datetime.datetime.fromtimestamp(t0).strftime('%Y-%m-%d %H:%M:%S') if t0 else '',
                        dw0_mm=dw0, types=[k for k, v in sorted(types.items(), key=lambda kv: kv[1])],
                        classes_extra={v: k for k, v in classes.items()})
            self.defects_meta = meta
            self.defects_bin = blob                       # kept in memory only
            self.defects_state = 'ready'
            del ids, tt, cw, dw, w, ln, ar, ty, cl, cam, side, trel, dwm
            trim_memory()
        except Exception as e:
            traceback.print_exc()
            self.defects_error = str(e)
            self.defects_state = 'error'

    def uuid_rows(self):
        m = self.indexes.get(('uuid_rows',))
        if m is None:
            t = self.table('defect')
            ci = t.col_index['UUID']
            m = {}
            for i in range(t.row_count()):
                k = _guid_key(t.row(i, columns=[ci])[0])
                if k:
                    m[k] = i
            self.indexes[('uuid_rows',)] = m
            trim_memory()
        return _GuidMap(m)

    # ---------- column index (e.g. defectimage.DefectId -> rows) ----------
    def index(self, table, column, wait=True):
        key = (table, column)
        if key in self.indexes:
            return self.indexes[key]
        with self.lock:
            ev = self.index_state.get(key)
            starter = ev is None
            if starter:
                ev = self.index_state[key] = threading.Event()
        if starter:
            try:
                t = self.table(table)
                ci = t.col_index[column]
                idx = {}
                fast = t.columns[ci].is_numeric
                for i in range(t.row_count()):            # built in memory (a few seconds on big tables)
                    v = (t.row_prefix(i, [ci]) if fast else t.row(i, columns=[ci]))[0]
                    r = idx.get(v)
                    if r is None:
                        idx[v] = i                        # most values have one row: keep a plain int
                    elif isinstance(r, int):
                        idx[v] = array.array('I', (r, i))
                    else:
                        r.append(i)
                self.indexes[key] = _RowIndex(idx)
                trim_memory()
            finally:
                ev.set()
        elif wait:
            ev.wait()
        return self.indexes.get(key)


PERIODS = {}
PERIODS_LOCK = threading.Lock()
DEFAULT_FOLDER = None


def get_period(path):
    path = os.path.abspath(path or DEFAULT_FOLDER)
    if not is_period_dir(path):
        raise FileNotFoundError('Khong phai thu muc du lieu FS5D / not an FS5D data folder: %s' % path)
    with PERIODS_LOCK:
        p = PERIODS.pop(path, None)
        if p is None:
            p = Period(path)
        PERIODS[path] = p                       # most recently used last
        old = []
        while len(PERIODS) > 2:                 # the open period + the one before it
            old.append(PERIODS.pop(next(iter(PERIODS))))
    for o in old:
        o.close()
    return p


def scan_periods(root, depth=3):
    """Period folders inside root (root itself, its children, ... down to `depth` levels).
    Does not look inside a period folder or a DefectImages folder."""
    out = []
    def walk(d, left):
        try:
            ents = sorted((e for e in os.scandir(d) if e.is_dir()), key=lambda e: e.name.lower())
        except OSError:
            return
        for e in ents:
            if is_period_dir(e.path):
                out.append(os.path.normpath(e.path))
            elif left > 1 and e.name.lower() != 'defectimages':
                walk(e.path, left - 1)
    if is_period_dir(root):
        return [os.path.normpath(root)]
    walk(root, depth)
    return out


def _inside(path, root):
    a, b = os.path.normcase(os.path.abspath(path)), os.path.normcase(os.path.abspath(root))
    return a == b or a.startswith(b.rstrip('\\/') + os.sep)


def data_root():
    r = SETTINGS.get('data_root')
    return r if r and os.path.isdir(r) else None


def find_periods(current=None):
    """Periods shown in the drop-down: those inside the data folder the user chose last
    (Settings > Open period), plus the siblings of the period that is open now.
    Periods remembered from older data folders are NOT mixed in."""
    current = current or DEFAULT_FOLDER
    root = data_root()
    paths = scan_periods(root) if root else []
    if current and not (root and _inside(current, root)):
        paths += scan_periods(os.path.dirname(os.path.abspath(current)), 1)
    out, seen = [], set()
    for full in paths:
        k = os.path.normcase(full)
        if k in seen:
            continue
        seen.add(k)
        name = os.path.relpath(full, root) if root and _inside(full, root) else os.path.basename(full)
        out.append(dict(path=full, name=name))
    return out


def json_safe(v):
    if isinstance(v, float):
        if math.isnan(v) or math.isinf(v):
            return None
        return v
    if isinstance(v, (bytes, bytearray)):
        return '0x' + bytes(v[:64]).hex() + ('...' if len(v) > 64 else '')
    return v


def image_candidates(url, period):
    url = (url or '').strip()
    if not url:
        return []
    cands = [url]
    low = url.replace('/', '\\')
    k = low.lower().find('defectimages\\')
    rel = low[k + len('defectimages\\'):] if k >= 0 else low.split(':\\', 1)[-1]
    parts = [x for x in rel.split('\\') if x]
    for r in image_roots(period):
        # e.g. root\2025\07\9\11\53\f.bmp, root\07\9\11\53\f.bmp, ..., root\f.bmp
        for s in range(len(parts)):
            cands.append(os.path.join(r, *parts[s:]))
    return cands


def image_roots(period):
    roots = list(SETTINGS.get('image_roots', []))
    for up in (period.folder, os.path.dirname(period.folder), os.path.dirname(os.path.dirname(period.folder))):
        roots.append(os.path.join(up, 'DefectImages'))
    return [r for r in roots if os.path.isdir(r)]


# filename -> full path, built by walking each image root once (in background).
# Image file names contain the defect GUID, so they are unique: the folder layout does not matter.
NAME_INDEX = {}          # root -> dict | None (building)
NAME_INDEX_LOCK = threading.Lock()


def _build_name_index(root):
    """Compact: file name -> folder number, GUID (16 bytes) -> folder number (+1 if .bin).
    Full paths are not kept (millions of long path strings used a lot of RAM)."""
    dirs, names, guids = [], {}, {}
    for dp, dn, fn in os.walk(root):
        if not fn:
            continue
        d = len(dirs)
        dirs.append(dp)
        for f in fn:
            names.setdefault(f.lower(), d)
            # image files carry the defect UUID in their name: {GUID}_<id>.bmp or <date>_<time>_<GUID>.bin
            m = defectbin.GUID_RE.search(f)
            if m:
                k = _guid_key(m.group(0))
                isbin = f.lower().endswith('.bin')
                if isbin or k not in guids:
                    guids[k] = d * 2 + (1 if isbin else 0)
    NAME_INDEX[root] = {'dirs': dirs, 'names': names, 'guids': guids}
    trim_memory()


_DIR_LIST = OrderedDict()          # small cache of folder listings for GUID lookups


def _list_dir(d):
    with NAME_INDEX_LOCK:
        if d in _DIR_LIST:
            _DIR_LIST.move_to_end(d)
            return _DIR_LIST[d]
    try:
        fl = os.listdir(d)
    except OSError:
        fl = []
    with NAME_INDEX_LOCK:
        _DIR_LIST[d] = fl
        while len(_DIR_LIST) > 16:
            _DIR_LIST.popitem(last=False)
    return fl


def _guid_path(idx, g):
    v = idx['guids'].get(_guid_key(g))
    if v is None:
        return None
    d, isbin = idx['dirs'][v // 2], v % 2
    gl = g.lower()
    best = None
    for f in _list_dir(d):
        fl = f.lower()
        if gl in fl:
            if fl.endswith('.bin') or not isbin:
                return os.path.join(d, f)
            best = best or os.path.join(d, f)
    return best


def name_index_status():
    return {r: (len(v['names']) if v is not None else 'building') for r, v in list(NAME_INDEX.items())}


def find_by_guid(guid, period):
    if not guid:
        return None
    g = guid.upper()
    for r in image_roots(period):
        idx = ensure_name_index(r)
        if idx:
            hit = _guid_path(idx, g)
            if hit:
                return hit
    return None


def index_building(period):
    return any(NAME_INDEX.get(r, 0) is None for r in image_roots(period))


IMG_CACHE = OrderedDict()
IMG_CACHE_LOCK = threading.Lock()


def load_bin(path):
    key = ('bin', path)
    with IMG_CACHE_LOCK:
        if key in IMG_CACHE:
            IMG_CACHE.move_to_end(key)
            return IMG_CACHE[key]
    r = defectbin.parse_bin(open(path, 'rb').read())
    res = dict(source='bin', path=path, info=r['info'], features=r.get('features'),
               channels=[(defectbin.plane_to_gray(p, r['w'], r['h'], r['pitch'], r['bits']), r['w'], r['h'])
                         for p in r['planes']])
    with IMG_CACHE_LOCK:
        IMG_CACHE[key] = res
        while len(IMG_CACHE) > 40:
            IMG_CACHE.popitem(last=False)
    return res


def defect_key(period, row):
    t = period.table('defect')
    uid, did = t.row(row, columns=[t.col_index['UUID'], t.col_index['DefectId']])
    return (uid or '').upper(), did


def defect_image_rows(period, did):
    try:
        it = period.table('defectimage')
    except KeyError:
        return []
    out = []
    for j in (period.index('defectimage', 'DefectId') or {}).get(did, []):
        out.append(dict(zip([c.name for c in it.columns], it.row(j))))
    return out


def load_defect_images(period, row):
    """All channel images of one defect: .bin found by defect UUID, else the .bmp files of defectimage."""
    uid, did = defect_key(period, row)
    p = find_by_guid(uid, period)
    if p and p.lower().endswith('.bin'):
        return load_bin(p)
    chans, paths, rows = [], [], defect_image_rows(period, did)
    for ir in rows:
        path = find_image(ir.get('URL'), period) or (p if p and p.lower().endswith('.bmp') else None)
        if not path:
            continue
        w, h, g = defectbin.read_bmp(open(path, 'rb').read())
        sy = ir.get('SizeY') or 0
        n = h // sy if sy and h % sy == 0 else 1
        hh = h // n
        for k in range(n):                       # a tall BMP holding n channels stacked vertically
            chans.append((g[k * hh * w:(k + 1) * hh * w], w, hh))
        paths.append(path)
    if not chans:
        return dict(source=None, channels=[], info={}, image_rows=rows)
    return dict(source='bmp', path='; '.join(paths), channels=chans, info={}, image_rows=rows)


def channel_png(res, ch, thumb, do_stretch):
    g, w, h = res['channels'][ch]
    if do_stretch:
        g = defectbin.stretch(g)
    if thumb:
        g, w, h = defectbin.downscale(g, w, h, max(1, -(-h // thumb)))
    return defectbin.png_gray(g, w, h)


def ensure_name_index(root):
    with NAME_INDEX_LOCK:
        if root in NAME_INDEX:
            return NAME_INDEX[root]
        NAME_INDEX[root] = None
    threading.Thread(target=_build_name_index, args=(root,), daemon=True).start()
    return None


def find_image(url, period):
    for c in image_candidates(url, period):
        try:
            if os.path.isfile(c):
                return c
        except OSError:
            pass
    base = os.path.basename((url or '').replace('/', '\\')).lower()
    if base:
        for r in image_roots(period):
            idx = ensure_name_index(r)
            if idx and base in idx['names']:
                return os.path.join(idx['dirs'][idx['names'][base]], base)
    return None


# ---------------------------------------------------------------- HTTP
class Handler(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(self, fmt, *args):
        pass

    def send(self, code, body, ctype='application/json; charset=utf-8', extra=None):
        if isinstance(body, str):
            body = body.encode('utf8')
        gz = 'gzip' in (self.headers.get('Accept-Encoding') or '') and len(body) > 4096 and \
             (ctype.startswith('application') or ctype.startswith('text'))
        if gz:
            body = gzip.compress(body, 5)
        self.send_response(code)
        self.send_header('Content-Type', ctype)
        self.send_header('Content-Length', str(len(body)))
        self.send_header('Cache-Control', 'no-store')
        if gz:
            self.send_header('Content-Encoding', 'gzip')
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def js(self, obj, code=200):
        self.send(code, json.dumps(_clean(obj), ensure_ascii=False))

    def do_POST(self):
        """POST = same API, with a JSON body merged into the query (for uploads too long for a URL)."""
        u = urllib.parse.urlparse(self.path)
        q = {k: v[-1] for k, v in urllib.parse.parse_qs(u.query, keep_blank_values=True).items()}
        if u.path == '/api/savefile':
            try:
                return self._savefile(u, q)
            except Exception as e:
                traceback.print_exc()
                return self.js({'error': str(e)}, 500)
        try:
            n = int(self.headers.get('Content-Length') or 0)
            if n > 5 * 1024 * 1024:
                return self.js({'error': 'Dữ liệu gửi lên quá lớn'}, 413)
            body = json.loads(self.rfile.read(n).decode('utf-8') or '{}') if n else {}
            q.update({k: v for k, v in body.items()})
        except ValueError:
            return self.js({'error': 'JSON không hợp lệ'}, 400)
        self._dispatch(u, q)

    def api_ping(self, q):
        """The page calls this every few seconds; in --noconsole mode the server quits when the calls stop."""
        global LAST_PING
        LAST_PING = time.time()
        return self.js({'ok': True, 'noconsole': NOCONSOLE, 'window': WINDOW is not None})

    def api_quit(self, q):
        """"Thoát" (Quit) button: stop the server (and the program)."""
        self.js({'ok': True})
        if WINDOW is not None:                  # own window: closing it ends webview.start() -> cleanup -> exit
            threading.Timer(0.3, WINDOW.destroy).start()
        else:
            threading.Timer(0.3, lambda: os._exit(0)).start()

    def _save_path(self, name):
        """Own-window mode: Windows "Save as" dialog (there is no browser download bar). None = cancelled."""
        import webview
        start = SETTINGS.get('save_dir') or ''
        r = WINDOW.create_file_dialog(webview.FileDialog.SAVE, directory=start if os.path.isdir(start) else '',
                                      save_filename=name or 'export')
        path = r if isinstance(r, str) else (r[0] if r else None)
        if path:
            SETTINGS['save_dir'] = os.path.dirname(path)            # next "Save as" starts there (registry)
            save_settings(SETTINGS)
        return path

    def _savefile(self, u, q):
        """POST /api/savefile?name=..  body = the file bytes (made by the page), or
        POST /api/savefile?src=/api/...  the server fetches one of its own exports and saves it."""
        if WINDOW is None:
            return self.js({'error': 'Chỉ dùng trong cửa sổ riêng'}, 400)
        n = int(self.headers.get('Content-Length') or 0)
        src = q.get('src') or ''
        if not src:
            data = self.rfile.read(n) if n else b''
            path = self._save_path(q.get('name'))
            if not path:
                return self.js({'cancelled': True})
            with open(path, 'wb') as f:
                f.write(data)
            return self.js({'path': path})
        if n:
            self.rfile.read(n)
        if not src.startswith('/api/') or src.startswith('/api/savefile'):
            return self.js({'error': 'src không hợp lệ'}, 400)
        import urllib.request, shutil
        try:
            resp = urllib.request.urlopen('http://127.0.0.1:%d%s' % (self.server.server_address[1], src), timeout=3600)
        except urllib.error.HTTPError as e:
            try:
                msg = json.loads(e.read().decode('utf-8')).get('error')
            except Exception:
                msg = str(e)
            return self.js({'error': msg}, 400)
        m = re.search(r'filename="([^"]+)"', resp.headers.get('Content-Disposition') or '')
        path = self._save_path(m.group(1) if m else q.get('name'))
        if not path:
            resp.close()
            return self.js({'cancelled': True})
        with open(path, 'wb') as f:
            shutil.copyfileobj(resp, f, 1 << 20)
        self.js({'path': path, 'export': resp.headers.get('X-FS5D-Export')})

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        q = {k: v[-1] for k, v in urllib.parse.parse_qs(u.query, keep_blank_values=True).items()}
        self._dispatch(u, q)

    def _dispatch(self, u, q):
        if u.path != '/api/ping':
            LAST_API[0] = time.time()
        try:
            if u.path in ('/', '/index.html'):
                return self.send(200, open(os.path.join(RES, 'static', 'index.html'), 'rb').read(),
                                 'text/html; charset=utf-8')
            if u.path.startswith('/static/') and u.path.endswith('.js'):
                fp = os.path.join(RES, 'static', os.path.basename(u.path))     # no sub-paths
                return self.send(200, open(fp, 'rb').read(), 'application/javascript; charset=utf-8')
            if u.path in ('/favicon.ico', '/static/fs5d.ico'):          # program icon (made by make_icon.py)
                return self.send(200, open(os.path.join(RES, 'static', 'fs5d.ico'), 'rb').read(), 'image/x-icon',
                                 {'Cache-Control': 'max-age=86400'})
            fn = getattr(self, 'api_' + u.path.strip('/').replace('api/', '').replace('/', '_'), None)
            if fn is None or not u.path.startswith('/api/'):
                return self.send(404, '{"error":"not found"}')
            return fn(q)
        except FileNotFoundError as e:
            self.js({'error': str(e)}, 404)
        except KeyError as e:
            self.js({'error': 'Khong tim thay / not found: %s' % e}, 404)
        except (ConnectionError, BrokenPipeError):
            pass
        except Exception as e:
            traceback.print_exc()
            try:
                self.js({'error': '%s: %s' % (type(e).__name__, e)}, 500)
            except Exception:
                pass

    # ---- API ----
    def api_periods(self, q):
        self.js({'periods': find_periods(q.get('p')), 'default': DEFAULT_FOLDER,
                 'image_roots': SETTINGS.get('image_roots', []), 'style': SETTINGS.get('style'),
                 'channel_names': SETTINGS.get('channel_names'), 'default_types': SETTINGS.get('default_types'),
                 'tc_presets': SETTINGS.get('tc_presets') or {}, 'tc_active': SETTINGS.get('tc_active'),
                 'theme': SETTINGS.get('theme') or 'system', 'dlmin': bool(SETTINGS.get('dlmin'))})

    def api_summary(self, q):
        p = get_period(q.get('p'))
        rec = SETTINGS.setdefault('recent', [])
        changed = False
        if p.folder in rec and rec[0] != p.folder:
            rec.remove(p.folder)
        if p.folder not in rec:
            rec.insert(0, p.folder); del rec[10:]; changed = True
        if not (data_root() and _inside(p.folder, data_root())):
            SETTINGS['data_root'] = os.path.dirname(p.folder)       # pasted/opened a period elsewhere
            changed = True
        if changed:
            save_settings(SETTINGS)
        p.start_defects()
        tabs = []
        for n in myisam.list_tables(p.folder):
            try:
                t = p.table(n)
                tabs.append(dict(name=n, rows=t.n_rows, deleted=t.myi['deleted'],
                                 format='Dynamic' if t.dynamic else 'Fixed',
                                 size=t.myd_size, columns=len(t.columns)))
            except Exception as e:
                tabs.append(dict(name=n, error=str(e)))
        mysql = p.table('defect').mysql_version
        self.js(dict(name=p.name, folder=p.folder, tables=tabs,
                     mysql_version='%d.%d.%d' % (mysql // 10000, mysql // 100 % 100, mysql % 100)))

    def api_defects_status(self, q):
        p = get_period(q.get('p'))
        p.start_defects()
        self.js(dict(state=p.defects_state, error=p.defects_error,
                     progress=getattr(p, 'defects_progress', 0), meta=p.defects_meta))

    def api_defects_bin(self, q):
        p = get_period(q.get('p'))
        if p.defects_state != 'ready':
            return self.js({'error': 'chua san sang'}, 409)
        self.send(200, p.defects_bin, 'application/octet-stream')

    def api_schema(self, q):
        p = get_period(q.get('p'))
        t = p.table(q['t'])
        self.js(dict(name=t.name, rows=t.n_rows, dynamic=t.dynamic,
                     columns=[dict(name=c.name, type=c.sql_type(), nullable=c.nullable,
                                   blob=c.is_blob, numeric=c.is_numeric) for c in t.columns]))

    def api_rows(self, q):
        p = get_period(q.get('p'))
        t = p.table(q['t'])
        off = max(0, int(q.get('offset', 0)))
        lim = max(1, min(2000, int(q.get('limit', 100))))
        col, op, val = q.get('col'), q.get('op', '='), q.get('val', '')
        n = t.row_count()
        if col:
            ci = t.col_index[col]
            c = t.columns[ci]
            match = _matcher(c, op, val)
            key = ('filter', t.name, col, op, val)
            hits = p.indexes.get(key)
            if hits is None:
                hits = [i for i in range(n) if match(t.row(i, columns=[ci])[0])]
                p.indexes[key] = hits
            sel = hits[off:off + lim]
            total = len(hits)
        else:
            sel = list(range(off, min(n, off + lim)))
            total = n
        rows = [[i] + t.row(i) for i in sel]
        self.js(dict(total=total, offset=off, rows=rows))

    def api_blob(self, q):
        p = get_period(q.get('p'))
        t = p.table(q['t'])
        i = int(q['row']); ci = t.col_index[q['col']]
        v = t.row(i, 'bytes', [ci])[0] or b''
        if q.get('download'):
            return self.send(200, v, 'application/octet-stream',
                             {'Content-Disposition': 'attachment; filename="%s_%d_%s.bin"' % (t.name, i, q['col'])})
        fmt = q.get('fmt', 'hex')
        out = dict(size=len(v))
        if fmt == 'f64' and len(v) >= 8:
            out['values'] = list(struct.unpack('<%dd' % (len(v) // 8), v[:len(v) // 8 * 8]))
        elif fmt == 'f32' and len(v) >= 4:
            out['values'] = list(struct.unpack('<%df' % (len(v) // 4), v[:len(v) // 4 * 4]))
        else:
            out['hex'] = v[:4096].hex()
        self.js(out)

    def api_export(self, q):
        p = get_period(q.get('p'))
        t = p.table(q['t'])
        buf = io.StringIO()
        w = csv.writer(buf)
        w.writerow([c.name for c in t.columns])
        for r in t.iter_rows():
            w.writerow(['' if v is None else v for v in r])
        data = ('\ufeff' + buf.getvalue()).encode('utf8')
        self.send(200, data, 'text/csv; charset=utf-8',
                  {'Content-Disposition': 'attachment; filename="%s_%s.csv"' % (p.name, t.name)})

    def api_defect(self, q):
        p = get_period(q.get('p'))
        t = p.table('defect')
        i = int(q['row'])
        r = dict(zip([c.name for c in t.columns], t.row(i)))
        did = r.get('DefectId')
        out = dict(row=i, defect=r)
        # images
        imgs = []
        try:
            it = p.table('defectimage')
            for j in (p.index('defectimage', 'DefectId') or {}).get(did, []):
                ir = dict(zip([c.name for c in it.columns], it.row(j)))
                ir['_row'] = j
                ir['_found'] = find_image(ir.get('URL'), p) is not None
                imgs.append(ir)
        except KeyError:
            pass
        out['images'] = imgs
        if q.get('data') == '1':
            try:
                dt = p.table('defectdata')
                rows = (p.index('defectdata', 'DefectId', wait=True) or {}).get(did, [])
                out['data'] = [dict(zip([c.name for c in dt.columns], dt.row(j))) for j in rows[:4]]
            except KeyError:
                out['data'] = []
        self.js(out)

    def api_image(self, q):
        p = get_period(q.get('p'))
        it = p.table('defectimage')
        r = dict(zip([c.name for c in it.columns], it.row(int(q['row']))))
        path = find_image(r.get('URL'), p)
        if not path:
            return self.js({'error': 'Khong tim thay file anh / image file not found', 'url': r.get('URL'),
                            'tried': image_candidates(r.get('URL'), p)[:6]}, 404)
        ext = os.path.splitext(path)[1].lower()
        ctype = {'.bmp': 'image/bmp', '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg',
                 '.tif': 'image/tiff', '.tiff': 'image/tiff'}.get(ext, 'application/octet-stream')
        self.send(200, open(path, 'rb').read(), ctype)


    # ---------------- defect images (Mosaic) ----------------
    def _png(self, body):
        self.send(200, body, 'image/png', {'Cache-Control': 'max-age=300'})

    def api_dimg(self, q):
        p = get_period(q.get('p'))
        res = load_defect_images(p, int(q['row']))
        ch = int(q.get('ch', 0))
        if ch >= len(res['channels']):
            return self.js({'error': 'khong co anh / no image', 'channels': len(res['channels'])}, 404)
        self._png(channel_png(res, ch, int(q.get('thumb', 0)), q.get('stretch') == '1'))

    def api_dinfo(self, q):
        p = get_period(q.get('p'))
        res = load_defect_images(p, int(q['row']))
        self.js(dict(source=res['source'], path=res.get('path'), info=res.get('info'),
                     channels=[dict(w=w, h=h) for _, w, h in res['channels']],
                     image_rows=res.get('image_rows'), building=index_building(p)))

    def api_imgavail(self, q):
        """Number of channel images per defect row (0 = none), without decoding them."""
        p = get_period(q.get('p'))
        out = []
        for r in [int(x) for x in q.get('rows', '').split(',') if x.strip()][:400]:
            uid, did = defect_key(p, r)
            path = find_by_guid(uid, p)
            if path and path.lower().endswith('.bin'):
                out.append(-1)                  # -1 = .bin present (channel count known when opened)
                continue
            n = sum(1 for ir in defect_image_rows(p, did) if find_image(ir.get('URL'), p))
            out.append(n)
        self.js(dict(avail=out, building=index_building(p),
                     roots=len(image_roots(p))))

    def _binpath(self, q):
        path = os.path.abspath((q.get('path') or '').strip().strip('"'))
        if not path.lower().endswith('.bin') or not os.path.isfile(path):
            raise FileNotFoundError('Khong tim thay file .bin / .bin file not found: %s' % path)
        return path

    def api_binfile(self, q):
        path = self._binpath(q)
        res = load_bin(path)
        info = dict(res['info'])
        match = None
        g = info.get('DefectUUID') or (defectbin.GUID_RE.search(os.path.basename(path)) or [None])[0]
        if g and q.get('p'):
            try:
                pp = get_period(q.get('p'))
                st = pp.defects_meta and pp.uuid_rows().get(g.upper())
                match = st
            except Exception:
                match = None
        f = res.get('features')
        self.js(dict(source='bin', path=path, info=info, row=match,
                     channels=[dict(w=w, h=h) for _, w, h in res['channels']],
                     features=[dict(name=f['name'] or '(file .bin)', values=f['values'])] if f else []))

    def _defect_features(self, p, did):
        try:
            dd = p.table('defectdata')
        except KeyError:
            return None
        ci = dd.col_index['FeatureSetData']
        for j in (p.index('defectdata', 'DefectId') or {}).get(did, []):
            fb = defectbin.parse_featureset(dd.row(j, 'bytes', [ci])[0] or b'')
            if fb:
                return fb
        return None

    def api_exportcsv(self, q):
        """POST {p, rows:[...]}: 1 row -> DataViewer-style CSV of that defect; several -> one table, a row per defect."""
        p = get_period(q.get('p'))
        rows = [int(r) for r in (q.get('rows') or [])][:200000]
        if not rows:
            return self.js({'error': 'Chưa chọn lỗi nào'}, 400)
        t = p.table('defect')
        names = [c.name for c in t.columns]
        lists = SETTINGS.get('feature_lists') or []
        nl = next((l for l in lists if l['name'] == SETTINGS.get('feature_list_active')), None)
        items = []
        for r in rows:
            d = dict(zip(names, t.row(r)))
            items.append((d, self._defect_features(p, d.get('DefectId'))))
        if len(items) == 1:
            d = items[0][0]
            ts = (d.get('Time') or '').replace(' ', '_').replace(':', '')
            fname = '%s_%s.csv' % (ts, (d.get('UUID') or '').upper())
            body = defectcsv.single_csv(d, items[0][1], nl)
        else:
            fname = '%s_%d_loi.csv' % (p.name, len(items))
            body = defectcsv.table_csv(items, nl)
        self.send(200, body, 'text/csv; charset=windows-1252', {'Content-Disposition': 'attachment; filename="%s"' % fname})

    def api_exportbin(self, q):
        """Download the defect as a .bin: the original file when the images are a .bin, otherwise one is
        built from the .bmp channels + defectimage + defectdata (header, pixels and feature block in the
        scanner's layout, plus the full defect record from the defect table). Checked against 2 scanner files:
        3 and 5 differing bytes in 403,166 / 233,462 (low bits of two 'top' doubles, < 0.0001 px)."""
        p = get_period(q.get('p'))
        row = int(q['row'])
        t = p.table('defect')
        d = dict(zip([c.name for c in t.columns], t.row(row)))
        res = load_defect_images(p, row)
        if not res['channels']:
            return self.js({'error': 'Lỗi này không có ảnh nên không xuất được .bin'}, 404)
        uid = (d.get('UUID') or '').upper()
        ts = (d.get('Time') or '0000-00-00 00:00:00').replace(' ', '_').replace(':', '')   # 2026-10-17_112906
        fname = '%s_%s.bin' % (ts, uid)
        if res['source'] == 'bin':
            body, how = open(res['path'], 'rb').read(), 'original'
        else:
            ir = (res.get('image_rows') or [{}])[0]
            info = dict(ir)
            info['ImageUUID'] = ir.get('UUID')
            if not info.get('Time'):
                info['Time'] = d.get('Time')
            feats = None
            try:
                dd = p.table('defectdata')
                for j in (p.index('defectdata', 'DefectId') or {}).get(d.get('DefectId'), []):
                    blob = dict(zip([c.name for c in dd.columns], dd.row(j, 'bytes'))).get('FeatureSetData')
                    feats = defectbin.parse_featureset(blob or b'')
                    if feats:
                        break
            except KeyError:
                pass
            # full scanner record built from the defect row (see defectbin.build_record)
            body = defectbin.build_bin(info, res['channels'], feats, d.get('TypeName'), d.get('ClassName'), uid, defect_row=d)
            how = 'built'
        self.send(200, body, 'application/octet-stream',
                  {'Content-Disposition': 'attachment; filename="%s"' % fname, 'X-FS5D-Export': how})

    def api_featnames(self, q):
        """Feature name lists (one per plant / recipe). GET: lists + the active one.
        POST {action: add|activate|delete|offset, name, text, offset}."""
        lists = SETTINGS.setdefault('feature_lists', [])
        act = q.get('action')
        find = lambda n: next((l for l in lists if l['name'] == n), None)
        if act == 'get':                     # one whole list, for "Xuất" (export) - read only
            l = find(q.get('name'))
            if not l:
                return self.js({'error': 'Không có danh sách này'}, 404)
            return self.js({'name': l['name'], 'names': l['names'], 'offset': l.get('offset')})
        if act == 'add':
            names = parse_feature_names(q.get('text') or '')
            if not names:
                return self.js({'error': 'Không đọc được tên đặc trưng nào. Mỗi dòng cần dạng "số = tên" '
                                         '(ví dụ "19 = Dist. Length BB").'}, 400)
            name = (q.get('name') or 'Danh sách').strip()[:80]
            old = find(name)
            if old:
                lists.remove(old)
            entry = {'name': name, 'names': {str(k): v for k, v in names.items()}, 'offset': None}
            if not re.search(r'^\s*\d+\s*=', q.get('text') or '', re.M):
                # a DataViewer CSV export: also keep how many decimals each value had, for "Xuất CSV"
                entry['decimals'] = {str(k): v for k, v in defectcsv.csv_decimals(q.get('text') or '').items()}
            lists.append(entry)
            SETTINGS['feature_list_active'] = name
        elif act == 'activate':
            SETTINGS['feature_list_active'] = q.get('name') if find(q.get('name')) else None
        elif act == 'delete':
            l = find(q.get('name'))
            if l:
                lists.remove(l)
            if SETTINGS.get('feature_list_active') == q.get('name'):
                SETTINGS['feature_list_active'] = lists[-1]['name'] if lists else None
        elif act == 'offset':
            l = find(q.get('name'))
            if l:
                v = str(q.get('offset', '')).strip()
                l['offset'] = int(v) if v.lstrip('-').isdigit() else None
        if act:
            save_settings(SETTINGS)
        active = find(SETTINGS.get('feature_list_active'))
        summ = []
        for l in lists:
            ks = [int(k) for k in l['names']]
            summ.append(dict(name=l['name'], count=len(ks), min=min(ks), max=max(ks), offset=l.get('offset')))
        self.js(dict(lists=summ, active=active['name'] if active else None,
                     names=active['names'] if active else None, offset=active.get('offset') if active else None))

    def api_features(self, q):
        """Feature values of one defect from the defectdata table (FeatureSetData blob + F0..F19)."""
        p = get_period(q.get('p'))
        uid, did = defect_key(p, int(q['row']))
        try:
            dd = p.table('defectdata')
        except KeyError:
            return self.js(dict(blocks=[], fcols=[]))
        names = [c.name for c in dd.columns]
        blocks, fcols = [], []
        for j in (p.index('defectdata', 'DefectId') or {}).get(did, []):
            r = dict(zip(names, dd.row(j, 'bytes')))
            fb = defectbin.parse_featureset(r.get('FeatureSetData') or b'')
            if fb:
                blocks.append(dict(name=fb['name'], values=fb['values'], DefectDataId=r.get('DefectDataId')))
            elif r.get('FeatureSetData'):
                blocks.append(dict(name='(không đọc được, %d byte)' % len(r['FeatureSetData']), values=[]))
            fcols.append({k: r[k] for k in names if k[:1] == 'F' and k[1:].isdigit()})
        self.js(dict(DefectId=did, blocks=blocks, fcols=fcols))

    def api_binimg(self, q):
        res = load_bin(self._binpath(q))
        ch = int(q.get('ch', 0))
        if ch >= len(res['channels']):
            return self.js({'error': 'khong co kenh / no channel %d' % ch}, 404)
        self._png(channel_png(res, ch, int(q.get('thumb', 0)), q.get('stretch') == '1'))

    def api_profiles(self, q):
        p = get_period(q.get('p'))
        t = p.table(q['t'])
        names = ['ProfileId', 'Time', 'PosYStart', 'Channel', 'Min', 'Max', 'Mean', 'StdDev', 'StartPos', 'EndPos']
        ix = [t.col_index[n] for n in names]
        key = ('profiles', t.name)
        rows = p.indexes.get(key)
        if rows is None:
            rows = [t.row(i, columns=ix) for i in range(t.row_count())]
            p.indexes[key] = rows
        self.js(dict(columns=names, rows=rows))

    def api_profile(self, q):
        p = get_period(q.get('p'))
        t = p.table(q['t'])
        i = int(q['row'])
        r = dict(zip([c.name for c in t.columns], t.row(i, 'bytes')))
        d = r.pop('Data') or b''
        px = r.pop('PosXorY') or b''
        r['values'] = list(struct.unpack('<%dd' % (len(d) // 8), d[:len(d) // 8 * 8]))
        r['positions'] = list(struct.unpack('<%dd' % (len(px) // 8), px[:len(px) // 8 * 8])) if px else None
        self.js(r)

    def api_cuts(self, q):
        """Knife positions for the defect map.
        length: webposition rows -> [PosYStart mm, Time, CutLeft, CutRight, [CutInner...]]  (outer + inner length cuts, mm CD)
        cross:  webevent type 11 'Cross Cut' -> [PosY mm, Time, Value = length of the plate just cut, mm]"""
        p = get_period(q.get('p'))
        key = ('cuts',)
        if key not in p.indexes:
            out = dict(length=[], cross=[])
            try:
                t = p.table('webposition')
                names = [c.name for c in t.columns]
                for i in range(t.row_count()):
                    r = dict(zip(names, t.row(i, 'bytes')))
                    ci = r.get('CutInner') or b''
                    inner = list(struct.unpack('<%dd' % (len(ci) // 8), ci[:len(ci) // 8 * 8])) if ci else []
                    out['length'].append([r.get('PosYStart'), r.get('Time'), r.get('CutLeft'), r.get('CutRight'), inner])
            except KeyError:
                pass
            try:
                t = p.table('webevent')
                ci = [t.col_index[n] for n in ('EventType', 'PosY', 'Time', 'Value')]
                for i in range(t.row_count()):
                    et, py, tm, val = t.row(i, columns=ci)
                    if et == 11:
                        out['cross'].append([py, tm, val])
            except KeyError:
                pass
            out['cross'].sort(key=lambda r: r[0] or 0)
            p.indexes[key] = out
        self.js(p.indexes[key])

    def api_webposition(self, q):
        p = get_period(q.get('p'))
        t = p.table('webposition')
        names = ['PosYStart', 'GrosEdgeLeft', 'GrosEdgeRight', 'NetEdgeLeft', 'NetEdgeRight', 'CutLeft', 'CutRight',
                 'Velocity', 'Time']
        ix = [t.col_index[n] for n in names if n in t.col_index]
        self.js(dict(columns=names, rows=[t.row(i, columns=ix) for i in range(t.row_count())]))


    # ---------------- what the program remembers ----------------
    def api_memory(self, q):
        rec = SETTINGS.setdefault('recent', [])
        changed = False
        if 'forget' in q:
            f = os.path.normcase(os.path.abspath(q['forget']))
            rec[:] = [r for r in rec if os.path.normcase(os.path.abspath(r)) != f]
            changed = True
        if q.get('free') == '1':
            with PERIODS_LOCK:
                cur = [k for k in PERIODS][-1:]
                old = [PERIODS.pop(k) for k in list(PERIODS) if k not in cur]
            for o in old:
                o.close()
            for pp in list(PERIODS.values()):
                pp.indexes = {k: v for k, v in pp.indexes.items() if k[0] not in ('filter', 'profiles', 'uuid_rows')}
            with IMG_CACHE_LOCK:
                IMG_CACHE.clear()
            trim_memory()
        if q.get('forget_all') == '1':
            rec.clear()
            SETTINGS.pop('data_root', None)
            changed = True
        if changed:
            save_settings(SETTINGS)
        self.js(dict(recent=[dict(path=r, exists=is_period_dir(r)) for r in rec],
                     cache=None, data_root=SETTINGS.get('data_root'), ram=process_memory(), periods_open=len(PERIODS), settings_store='HKEY_CURRENT_USER\\' + REG_KEY))

    def api_pick(self, q):
        """Open a native Windows folder/file dialog on this PC and return the chosen path.
        A browser page cannot learn real local paths, but this server runs on the same PC."""
        kind = q.get('kind', 'folder')
        start = q.get('start') or ''
        if not os.path.isdir(start):
            start = os.path.dirname(start) if os.path.isdir(os.path.dirname(start)) else (DEFAULT_FOLDER or '')
        title = q.get('title') or ('Chọn file .bin' if kind == 'bin' else 'Chọn thư mục')
        if WINDOW is not None:
            import webview
            if kind == 'bin':
                r = WINDOW.create_file_dialog(webview.FileDialog.OPEN, directory=start,
                                              file_types=('FS5D defect image (*.bin)', 'All files (*.*)'))
            else:
                r = WINDOW.create_file_dialog(webview.FileDialog.FOLDER, directory=start)
            path = r if isinstance(r, str) else (r[0] if r else '')
            return self._picked(kind, path)
        import subprocess
        cmd = ([sys.executable] if FROZEN else [sys.executable, os.path.abspath(__file__)]) + ['--pick', kind, start, title]
        try:
            # the path comes back as UTF-8 bytes, so Vietnamese folder names stay intact
            out = subprocess.run(cmd, capture_output=True, timeout=600, encoding='utf-8',
                                 creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        except subprocess.TimeoutExpired:
            return self.js({'path': None, 'error': 'Hết thời gian chờ chọn'})
        return self._picked(kind, (out.stdout or '').strip())

    def _picked(self, kind, path):
        res = {'path': os.path.normpath(path) if path else None}
        if path and kind == 'period' and not is_period_dir(path):
            # a parent folder was picked: it becomes the data folder, offer the period folders inside it
            res['periods'] = scan_periods(path)
            if res['periods']:
                SETTINGS['data_root'] = os.path.normpath(path)
                save_settings(SETTINGS)
        self.js(res)

    def api_settings(self, q):
        if q.get('dlmin') in ('0', '1'):
            SETTINGS['dlmin'] = q['dlmin'] == '1'
            save_settings(SETTINGS)
        if q.get('theme') in ('system', 'light', 'dark'):
            SETTINGS['theme'] = q['theme']
            save_settings(SETTINGS)
        if 'tc_presets' in q:
            # advanced Type x Class filter presets: {name: {typeName: [class, ...]}}, active = name or None
            v = json.loads(q['tc_presets'] or '{}')
            SETTINGS['tc_presets'] = {str(n)[:80]: {str(t)[:80]: [str(c)[:20] for c in cl][:64]
                                                    for t, cl in (m or {}).items()}
                                      for n, m in list(v.items())[:100]}
            act = q.get('tc_active') or None
            SETTINGS['tc_active'] = act if act in SETTINGS['tc_presets'] else None
            save_settings(SETTINGS)
        elif 'tc_active' in q:
            act = q.get('tc_active') or None
            SETTINGS['tc_active'] = act if act in (SETTINGS.get('tc_presets') or {}) else None
            save_settings(SETTINGS)
        if 'default_types' in q:
            v = json.loads(q['default_types'] or 'null')
            SETTINGS['default_types'] = [str(x)[:80] for x in v][:200] if v is not None else None   # None = built-in list
            save_settings(SETTINGS)
        if 'channel_names' in q:
            v = json.loads(q['channel_names'] or 'null')
            SETTINGS['channel_names'] = [str(x)[:40] for x in v][:16] if v else None   # None = defaults
            save_settings(SETTINGS)
        if 'style' in q:
            st = json.loads(q['style'] or '{}')
            SETTINGS['style'] = {'symbols': {str(k): str(v) for k, v in (st.get('symbols') or {}).items()},
                                 'class_colors': {str(k): str(v) for k, v in (st.get('class_colors') or {}).items()}}
            save_settings(SETTINGS)
        if 'image_roots' in q:
            roots = [r.strip().strip('"') for r in q['image_roots'].split('\n') if r.strip()]
            SETTINGS['image_roots'] = roots
            save_settings(SETTINGS)
            with NAME_INDEX_LOCK:
                for r in roots:
                    if NAME_INDEX.get(r, 0) is not None:
                        NAME_INDEX.pop(r, None)       # force rebuild (files may have been copied since)
            for r in roots:
                if os.path.isdir(r):
                    ensure_name_index(r)
        roots = SETTINGS.get('image_roots', [])
        st = name_index_status()
        self.js(dict(image_roots=roots, exists=[os.path.isdir(r) for r in roots],
                     indexed=[st.get(r) for r in roots], style=SETTINGS.get('style'),
                     channel_names=SETTINGS.get('channel_names'), default_types=SETTINGS.get('default_types'),
                     tc_presets=SETTINGS.get('tc_presets') or {}, tc_active=SETTINGS.get('tc_active')))


def parse_feature_names(text):
    """'19 = Dist. Length BB' (also '19<TAB>name', '19;name', '19,name') -> {19: 'Dist. Length BB'}.
    Header or blank lines are skipped."""
    import re
    out = {}
    for line in text.splitlines():
        m = re.match(r'\s*(\d+)\s*(?:=|\t|;|,|:)\s*(.*?)\s*$', line)
        if m and m.group(2):
            out[int(m.group(1))] = m.group(2)
    if len(out) >= 10:
        return out
    # Otherwise: a defect exported from the plant DataViewer as CSV ("name,value" per line: the defect
    # fields first, then every feature in stored order). Names are numbered by line; the automatic offset
    # (number of names - number of values) then points the first feature value at its line.
    # Checked on a CSV + .bin of the same defect: 564/564 values in the same order.
    out = {}
    for line in text.splitlines():
        parts = re.split(r'[,;\t](?=[^,;\t]*$)', line.strip(), maxsplit=1)
        if len(parts) == 2 and parts[0].strip():
            out[len(out)] = parts[0].strip()
    return out if len(out) >= 50 else {}


def _matcher(c, op, val):
    if c.is_numeric:
        try:
            v = float(val)
        except ValueError:
            v = None
        ops = {'=': lambda x: x is not None and x == v, '!=': lambda x: x != v,
               '>': lambda x: x is not None and x > v, '<': lambda x: x is not None and x < v,
               '>=': lambda x: x is not None and x >= v, '<=': lambda x: x is not None and x <= v}
        if op in ops and v is not None:
            return ops[op]
    s = val.lower()
    if op == '=':
        return lambda x: x is not None and str(x).lower() == s
    if op == '!=':
        return lambda x: x is None or str(x).lower() != s
    if op in ('>', '<', '>=', '<='):
        f = {'>': lambda a: a > val, '<': lambda a: a < val, '>=': lambda a: a >= val, '<=': lambda a: a <= val}[op]
        return lambda x: x is not None and f(str(x))
    return lambda x: x is not None and s in str(x).lower()   # 'contains'


def _clean(o):
    if isinstance(o, float):
        return None if (math.isnan(o) or math.isinf(o)) else o
    if isinstance(o, dict):
        return {str(k): _clean(v) for k, v in o.items()}
    if isinstance(o, (list, tuple)):
        return [_clean(v) for v in o]
    if isinstance(o, (bytes, bytearray)):
        return json_safe(o)
    return o


LAST_PING = None
IDLE_EXIT = 45          # seconds without a page (all tabs closed) before a --noconsole build quits
FIRST_WAIT = 180        # the browser may be slow to open the first time


def _idle_watch():
    t0 = time.time()
    while True:
        time.sleep(5)
        now = time.time()
        if LAST_PING is None:
            if now - t0 > FIRST_WAIT:
                os._exit(0)
        elif now - LAST_PING > IDLE_EXIT:
            os._exit(0)


WINDOW = None           # the pywebview window in own-window mode


def _has_webview():
    try:
        import webview      # noqa: F401
        return True
    except Exception:
        return False


def run_window(url, srv):
    """Show the page in a window of its own (Microsoft Edge WebView2 via pywebview) instead of a browser.
    The browser data (cache) goes to a temporary folder that is deleted when the window closes.
    Returns False if the window could not be opened."""
    global WINDOW
    import webview, tempfile, shutil
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    store = tempfile.mkdtemp(prefix='FS5D_view_')
    ok = True
    try:
        WINDOW = webview.create_window('FS5D Data Viewer', url, width=1500, height=950, min_size=(900, 600),
                                       maximized=True, background_color='#1b1d21', text_select=True)
        webview.start(private_mode=True, storage_path=store, icon=os.path.join(RES, 'static', 'fs5d.ico'))
    except Exception:
        traceback.print_exc()
        ok = False
    finally:
        WINDOW = None
        time.sleep(0.5)                                  # let WebView2 let go of its files
        shutil.rmtree(store, ignore_errors=True)
    if ok:
        os._exit(0)
    return False


def main():
    global DEFAULT_FOLDER
    ap = argparse.ArgumentParser(description='FS5D Data Viewer')
    ap.add_argument('folder', nargs='?', help='fs5d_YYYYMMDD_HHMM data folder')
    ap.add_argument('--port', type=int, default=8765)
    ap.add_argument('--no-browser', action='store_true')
    ap.add_argument('--window', action='store_true', help='UI in its own window (needs pywebview)')
    ap.add_argument('--browser', action='store_true', help='UI in the browser (default when running the .py)')
    a = ap.parse_args()
    folder = a.folder
    if not folder:
        root = data_root()
        rec = [r for r in SETTINGS.get('recent', []) if is_period_dir(r) and (not root or _inside(r, root))]
        if rec:
            folder = rec[0]
        elif root and scan_periods(root):
            folder = scan_periods(root)[-1]                   # newest period in the chosen data folder
        else:
            for guess in (os.path.join(EXE_DIR, '5D MySQL'), os.path.join(os.path.dirname(EXE_DIR), '5D MySQL')):
                if os.path.isdir(guess):
                    subs = [os.path.join(guess, n) for n in sorted(os.listdir(guess)) if is_period_dir(os.path.join(guess, n))]
                    if subs:
                        folder = subs[0]
                        break
    # no period yet: start anyway, the page opens Settings -> "Mở period khác"
    DEFAULT_FOLDER = os.path.abspath(folder) if folder and is_period_dir(folder) else None
    if DEFAULT_FOLDER:
        get_period(DEFAULT_FOLDER).start_defects()
    srv = None
    for port in range(a.port, a.port + 20):                  # another copy may already use the port
        try:
            srv = ThreadingHTTPServer(('127.0.0.1', port), Handler)   # 127.0.0.1: this PC only
            break
        except OSError:
            continue
    if srv is None:
        print('Could not open a port in %d-%d' % (a.port, a.port + 19)); sys.exit(1)
    url = 'http://127.0.0.1:%d/' % srv.server_address[1]
    print('FS5D Data Viewer is running at %s  (close this window or press Ctrl+C to quit)\nData: %s'
          % (url, DEFAULT_FOLDER or '(none yet - Settings > Open another period)'))
    threading.Thread(target=_idle_trimmer, daemon=True).start()
    # own window: asked for, or the .exe was built with pywebview inside (build_exe.bat window)
    if (a.window or (FROZEN and not a.browser)) and not a.no_browser and _has_webview():
        if run_window(url, srv):
            return
        print('Could not open its own window (Microsoft Edge WebView2 missing?) - using the browser.')
    if not a.no_browser:
        threading.Timer(0.8, lambda: webbrowser.open(url)).start()
    if NOCONSOLE:
        threading.Thread(target=_idle_watch, daemon=True).start()
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == '__main__':
    main()
