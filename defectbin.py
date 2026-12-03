"""
Reader for FS5D defect image files.

1) .bin  (e.g. 2026-10-17_112906_<DefectUUID>.bin) - one defect, all channels.
   Layout recovered from a sample file (little-endian):

   off  size  field
   0x00  2    unknown (00 01)
   0x02  4    Bank                 (uint32)
   0x06  4    Camera               (uint32)
   0x0a  8    ImagePixelCWmin      (double)
   0x12  8    ImagePixelDWmin      (double)
   0x1a  8    ScaleX               (double)
   0x22  8    ScaleY               (double)
   0x2a  1    unknown (01)
   0x2b 16    image UUID           (.NET Guid bytes)
   0x3b  8    Time                 (double, OLE Automation date)
   0x43  4    ByteOrder
   0x47  4    NumChannels          (per plane)
   0x4b  4    BitPerChannel
   0x4f  4    LinePitch            (bytes per row)
   0x53  4    SizeX
   0x57  4    SizeY
   0x5b  4    data length N
   0x5f  N    pixel data: P planes of LinePitch*SizeY bytes, one plane per channel (P = 6 in the sample)
   then       feature block + defect record (type name, class, defect UUID ...) - only partly decoded.

   Same fields, same order as the `defectimage` table.

2) .bmp  referenced by defectimage.URL (older systems): one grey image; if its height is
   n * SizeY it is split into n channels.
"""
import struct, zlib, datetime, re, uuid, math

HDR = 0x5f


def _guid(b):
    return str(uuid.UUID(bytes_le=bytes(b))).upper()


def parse_bin(data, with_pixels=True):
    if len(data) < HDR:
        raise ValueError('file .bin qua ngan')
    u32 = lambda o: struct.unpack_from('<I', data, o)[0]
    f64 = lambda o: struct.unpack_from('<d', data, o)[0]
    w, h, pitch, bits, n = u32(0x53), u32(0x57), u32(0x4f), u32(0x4b), u32(0x5b)
    if not (0 < w <= 20000 and 0 < h <= 20000 and bits in (8, 16) and pitch >= w * bits // 8
            and HDR + n <= len(data)):
        raise ValueError('unknown .bin format (w=%d h=%d bits=%d n=%d)' % (w, h, bits, n))
    plane = pitch * h
    nplanes = n // plane if plane else 0
    oa = f64(0x3b)
    try:
        t = (datetime.datetime(1899, 12, 30) + datetime.timedelta(days=oa)).strftime('%Y-%m-%d %H:%M:%S')
    except (OverflowError, ValueError):
        t = None
    info = dict(Bank=u32(0x02), Camera=u32(0x06), ImagePixelCWmin=f64(0x0a), ImagePixelDWmin=f64(0x12),
                ScaleX=f64(0x1a), ScaleY=f64(0x22), ImageUUID=_guid(data[0x2b:0x3b]), Time=t, OADate=oa,
                ByteOrder=u32(0x43), NumChannels=u32(0x47), BitPerChannel=bits, LinePitch=pitch,
                SizeX=w, SizeY=h, DataLength=n, Planes=nplanes)
    tail = data[HDR + n:]
    # length-prefixed, NUL-terminated ASCII strings in the tail (type name, class ...)
    strs = []
    for m in re.finditer(rb'(?s)(.{4})([\x20-\x7e]{1,63})\x00', tail):
        L = struct.unpack('<I', m.group(1))[0]
        if len(m.group(2)) < L <= 64:
            strs.append(m.group(2).decode('ascii'))
    info['Strings'] = strs
    # the defect record repeats the time; the 16 bytes just before it are the defect UUID
    k = tail.find(data[0x3b:0x43], 16)
    while k >= 16:
        try:
            g = _guid(tail[k - 16:k])
            if g != info['ImageUUID'] and g.count('0') < 28:
                info['DefectUUID'] = g
                break
        except ValueError:
            pass
        k = tail.find(data[0x3b:0x43], k + 1)
    if strs:
        info['TypeName'] = strs[0]
        cls = [s for s in strs[1:] if s.isdigit()]
        if cls:
            info['ClassName'] = cls[0]
    out = dict(info=info, w=w, h=h, bits=bits, pitch=pitch, features=parse_featureset(tail))
    if with_pixels:
        out['planes'] = [data[HDR + k * plane:HDR + (k + 1) * plane] for k in range(nplanes)]
    return out


def plane_to_gray(plane, w, h, pitch, bits):
    """Return w*h 8-bit grey bytes (top-down)."""
    if bits == 8:
        if pitch == w:
            return bytes(plane[:w * h])
        return b''.join(plane[y * pitch:y * pitch + w] for y in range(h))
    out = bytearray(w * h)
    for y in range(h):
        row = plane[y * pitch:y * pitch + 2 * w]
        out[y * w:(y + 1) * w] = row[1::2]       # high byte of little-endian 16-bit
    return bytes(out)


def read_bmp(data):
    """Minimal BMP reader -> (w, h, grey bytes top-down). 8-bit palette, 24/32-bit."""
    if data[:2] != b'BM':
        raise ValueError('not a BMP')
    off = struct.unpack_from('<I', data, 10)[0]
    w, h, _, bpp = struct.unpack_from('<iiHH', data, 18)
    comp = struct.unpack_from('<I', data, 30)[0]
    if comp not in (0, 3):
        raise ValueError('BMP nen (compression %d) chua ho tro' % comp)
    top_down = h < 0
    h = abs(h)
    stride = ((w * bpp + 31) // 32) * 4
    pal = None
    if bpp == 8:
        ncol = struct.unpack_from('<I', data, 46)[0] or 256
        hs = struct.unpack_from('<I', data, 14)[0]
        p0 = 14 + hs
        pal = [(data[p0 + 4 * k + 2] * 299 + data[p0 + 4 * k + 1] * 587 + data[p0 + 4 * k] * 114) // 1000
               for k in range(ncol)]
        lut = bytes(pal + [0] * (256 - len(pal)))
    out = bytearray(w * h)
    for y in range(h):
        sy = y if top_down else h - 1 - y
        row = data[off + sy * stride:off + sy * stride + stride]
        if bpp == 8:
            out[y * w:(y + 1) * w] = row[:w].translate(lut)
        elif bpp in (24, 32):
            k = bpp // 8
            out[y * w:(y + 1) * w] = bytes((row[x * k + 2] * 299 + row[x * k + 1] * 587 + row[x * k] * 114) // 1000
                                           for x in range(w))
        else:
            raise ValueError('BMP %d bit chua ho tro' % bpp)
    return w, h, bytes(out)


def stretch(gray):
    """Contrast stretch between the 1st and 99th percentile."""
    hist = [0] * 256
    for v in gray:
        hist[v] += 1
    n = len(gray)
    lo_n, hi_n = n * 0.01, n * 0.99
    acc, lo, hi = 0, 0, 255
    for v in range(256):
        acc += hist[v]
        if acc >= lo_n:
            lo = v
            break
    acc = 0
    for v in range(256):
        acc += hist[v]
        if acc >= hi_n:
            hi = v
            break
    if hi <= lo:
        return gray
    lut = bytes(max(0, min(255, (v - lo) * 255 // (hi - lo))) for v in range(256))
    return gray.translate(lut)


def downscale(gray, w, h, step):
    if step <= 1:
        return gray, w, h
    nw, nh = (w + step - 1) // step, (h + step - 1) // step
    out = bytearray(nw * nh)
    for y in range(nh):
        row = gray[y * step * w:(y * step + 1) * w]
        out[y * nw:(y + 1) * nw] = row[::step]
    return bytes(out), nw, nh


def png_gray(gray, w, h):
    raw = b''.join(b'\x00' + gray[y * w:(y + 1) * w] for y in range(h))

    def chunk(t, b):
        return struct.pack('>I', len(b)) + t + b + struct.pack('>I', zlib.crc32(t + b) & 0xffffffff)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 0, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(raw, 6)) + chunk(b'IEND', b''))


def _featureset_at(b, g):
    """Try to read a feature block whose 16-byte type GUID starts at offset g."""
    if g + 24 > len(b):
        return None
    nl = struct.unpack_from('<I', b, g + 16)[0]
    if nl > 256 or nl % 2:
        return None
    o = g + 20
    if nl:
        try:
            name = b[o:o + nl].decode('utf-16le')
        except UnicodeDecodeError:
            return None
        if not name.isprintable() or b[o + nl:o + nl + 2] != b'\x00\x00':
            return None
        o += nl + 2
    else:
        name = ''
    if o + 4 > len(b):
        return None
    n = struct.unpack_from('<I', b, o)[0]
    if not 0 < n <= 100000 or o + 4 + 8 * n > len(b):
        return None
    return dict(name=name, type_guid=_guid(b[g:g + 16]), values=list(struct.unpack_from('<%dd' % n, b, o + 4)),
                end=o + 4 + 8 * n)


def parse_featureset(b):
    """Feature block: the defectdata.FeatureSetData blob, or the block after the pixels in a .bin.

       a1 18 32 01 01 00 00 00 | 16-byte type GUID | uint32 name_bytes | UTF-16 name + 00 00 (absent if 0)
       | uint32 count | count x double                       (in a .bin the GUID starts at offset 6)
       Seen: "FS5D-ImageBlobber" = 564 values (defects with an image), "Profile Data" = 136 values
       (optical defects); the .bin block has no name. Only numbers are stored, not the feature names.
    """
    if not b:
        return None
    best = None
    for g in range(0, 40):
        r = _featureset_at(b, g)
        if r:
            if r['end'] == len(b):          # a database blob is exactly one block
                return r
            best = best or r
    return best


def _oadate(s):
    """'YYYY-MM-DD HH:MM:SS' -> OLE Automation date (days since 1899-12-30)."""
    t = datetime.datetime.strptime(s, '%Y-%m-%d %H:%M:%S')
    return (t - datetime.datetime(1899, 12, 30)).total_seconds() / 86400.0


def build_header(info, w, h, nplanes):
    """The 0x5F-byte header written by the scanner (layout in the module docstring)."""
    b = bytearray(HDR)
    b[0:2] = b'\x00\x01'
    struct.pack_into('<II', b, 0x02, int(info.get('Bank') or 0), int(info.get('Camera') or 0) & 0xffffffff)
    struct.pack_into('<dddd', b, 0x0a, float(info.get('ImagePixelCWmin') or 0), float(info.get('ImagePixelDWmin') or 0),
                     float(info.get('ScaleX') or 1.0), float(info.get('ScaleY') or 1.0))
    b[0x2a] = 1
    img_uuid = info.get('ImageUUID') or info.get('UUID')
    b[0x2b:0x3b] = uuid.UUID(img_uuid).bytes_le if img_uuid else bytes(16)
    struct.pack_into('<d', b, 0x3b, info['OADate'] if 'OADate' in info else _oadate(info['Time']))
    struct.pack_into('<IIIIIII', b, 0x43, int(info.get('ByteOrder') or 1), int(info.get('NumChannels') or 1), 8, w, w, h,
                     w * h * nplanes)
    return bytes(b)


def build_feature_block(fb):
    """Feature block as it appears after the pixels of a .bin (no name; type GUID kept)."""
    vals = fb['values']
    return (b'\x01\x01\x00\x00\x00\x01' + uuid.UUID(fb['type_guid']).bytes_le + struct.pack('<I', 0)
            + struct.pack('<I', len(vals)) + struct.pack('<%dd' % len(vals), *vals))


# ---------------------------------------------------------------- defect record (end of a .bin)
# Layout recovered from 3 scanner files (all other bytes are identical in the three).
#   0 i32 Version(3)  4 i32 1  16 i32 1
#  20 8 doubles "index" rect   (center CD, center MD, left, top, width, length, area, diagonal)   84 i32 1
#  88 8 doubles image rect (px)                                                                  152 i32 1
# 156 8 doubles mechanical rect (mm)                                                             220 i32 1
# 224 8 doubles material rect (mechanical rect relative to its centre)                           288 i32 1
# 292 8 doubles same as material                                                                 356 d ResolutionCD, 364 d ResolutionMD
# 372/424/476/500 i32 1   484 d width, 492 d length (mm)   524 u8 1
# 525 TypeUUID(16)  541 ClassUUID(16)  557 i32 Priority  569 i32 n + type name (ASCII, NUL, 0xFD pad; n = 2*len)
#     i32 m + class name (same rule), then 138 bytes:
#     +4 i32 1, +25 u8 1, +26 defect UUID(16), +42 d time (OLE), +58 i32 Camera, +62 i32 Type, +66 i32 Description,
#     +78 i32 Channel, +82 i32 BlobId (No.), +90 d time, +98 i32 BlobId0 (No0)
REC_SUFFIX_LEN = 138


def _g15(x):
    """The scanner writes these doubles rounded to 15 significant digits."""
    return float('%.15g' % float(x or 0.0))


def _strbuf(s):
    b = (s or '').encode('ascii', 'replace')
    n = 2 * len(b)
    body = (b + b'\x00')[:n] if n else b''
    return struct.pack('<i', n) + body + b'\xfd' * (n - len(body))


def build_record(d, oadate):
    """Defect record from a row of the `defect` table (dict). Bit-exact for every field except four
    'top/left' doubles of the index/image rectangles, which the scanner derives from an unrounded
    image centre that the database does not keep (difference < 0.002 px)."""
    mcx, mcy = _g15(d.get('MechanicalCenterCW')), _g15(d.get('MechanicalCenterDW'))
    ml, mt = _g15(d.get('MechanicalBoundingBoxLeft')), _g15(d.get('MechanicalBoundingBoxTop'))
    mw, mL = _g15(d.get('MechanicalBoundingBoxWidth')), _g15(d.get('MechanicalBoundingBoxLength'))
    ma, md = _g15(d.get('MechanicalArea')), _g15(d.get('MechanicalDiagonal'))
    rx, ry = _g15(d.get('ResolutionCW')), _g15(d.get('ResolutionDW'))
    w = mw / rx if rx else 0.0
    l = mL * (1 / ry) if ry else 0.0                  # this exact form matches the scanner bit for bit
    diag = math.sqrt(w * w + l * l)

    def px_rect(cx, cy, area, dg):
        left = cx - (mcx - ml) / rx if rx else cx
        top = cy + (mt - mcy) * (1 / ry) if ry else cy
        return [cx, cy, left, top, w, l, area, dg]
    rec = bytearray(569)
    struct.pack_into('<i', rec, 0, int(d.get('Version') or 3))
    for o in (4, 16, 84, 152, 220, 288, 372, 424, 476, 500):
        struct.pack_into('<i', rec, o, 1)
    rec[524] = 1
    icx, icy = float(d.get('IndexCenterCW') or 0), float(d.get('IndexCenterDW') or 0)
    gcx, gcy = float(d.get('ImageCenterCW') or 0), float(d.get('ImageCenterDW') or 0)
    struct.pack_into('<8d', rec, 20, *px_rect(icx, icy, ma / (rx * ry) if rx and ry else 0.0, diag))
    struct.pack_into('<8d', rec, 88, *px_rect(gcx, gcy, float(d.get('ImageArea') or 0), _g15(d.get('ImageDiagonal'))))
    struct.pack_into('<8d', rec, 156, mcx, mcy, ml, mt, mw, mL, ma, md)
    rel = [0.0, 0.0, ml - mcx, mt - mcy, mw, mL, ma, md]
    struct.pack_into('<8d', rec, 224, *rel)
    struct.pack_into('<8d', rec, 292, *rel)
    struct.pack_into('<dd', rec, 356, rx, ry)
    struct.pack_into('<dd', rec, 484, mw, mL)
    for o, key in ((525, 'TypeUUID'), (541, 'ClassUUID')):
        g = d.get(key)
        if g:
            rec[o:o + 16] = uuid.UUID(g).bytes_le
    struct.pack_into('<i', rec, 557, int(d.get('Priority') or 0))
    suf = bytearray(REC_SUFFIX_LEN)
    struct.pack_into('<i', suf, 4, 1)
    suf[25] = 1
    if d.get('UUID'):
        suf[26:42] = uuid.UUID(d['UUID']).bytes_le
    struct.pack_into('<d', suf, 42, oadate)
    struct.pack_into('<d', suf, 90, oadate)
    for o, key, dflt in ((58, 'Camera', 0), (62, 'Type', -1), (66, 'Description', -1), (78, 'Channel', 0),
                         (82, 'BlobId', 0), (98, 'BlobId0', 0)):
        v = d.get(key)
        struct.pack_into('<i', suf, o, int(dflt if v is None else v))
    return bytes(rec) + _strbuf(d.get('TypeName')) + _strbuf(d.get('ClassName')) + bytes(suf)


def parse_record(t):
    """Inverse of build_record (used to check the layout on scanner files)."""
    D = lambda o: list(struct.unpack_from('<8d', t, o))
    nb = struct.unpack_from('<i', t, 569)[0]
    tn = t[573:573 + nb].split(b'\x00')[0].decode('ascii', 'replace')
    o = 573 + nb
    cb = struct.unpack_from('<i', t, o)[0]
    cn = t[o + 4:o + 4 + cb].split(b'\x00')[0].decode('ascii', 'replace')
    s = o + 4 + cb
    i32 = lambda k: struct.unpack_from('<i', t, s + k)[0]
    return dict(Version=struct.unpack_from('<i', t, 0)[0], index=D(20), image=D(88), mech=D(156), material=D(224),
                ResolutionCW=struct.unpack_from('<d', t, 356)[0], ResolutionDW=struct.unpack_from('<d', t, 364)[0],
                TypeUUID=_guid(t[525:541]), ClassUUID=_guid(t[541:557]), Priority=struct.unpack_from('<i', t, 557)[0],
                TypeName=tn, ClassName=cn, UUID=_guid(t[s + 26:s + 42]), OADate=struct.unpack_from('<d', t, s + 42)[0],
                Camera=i32(58), Type=i32(62), Description=i32(66), Channel=i32(78), BlobId=i32(82), BlobId0=i32(98))


def build_bin(info, channels, features=None, type_name=None, class_name=None, defect_uuid=None, defect_row=None):
    """Write a .bin: scanner header + all channel planes + feature block + a SHORT defect record
    (type name, class, defect UUID, time). The scanner's own record after the features is ~725 bytes
    of fields that are not in the database, so it is not reproduced; this viewer reads the short one."""
    w, h = channels[0][1], channels[0][2]
    planes = [g for g, cw, ch in channels if cw == w and ch == h]
    out = [build_header(info, w, h, len(planes))] + planes
    if features:
        out.append(build_feature_block(features))
    oa = info['OADate'] if 'OADate' in info else _oadate(info['Time'])
    if defect_row:
        # full scanner record, from the defect table row
        out.append(build_record(defect_row, oa))
    else:
        # short record (no database row available): type name, class, defect UUID, time
        rec = b''
        for s in (type_name, class_name):
            if s:
                sb = s.encode('ascii', 'replace') + b'\x00'
                rec += struct.pack('<I', len(sb) + 1) + sb + b'\x00'
        if defect_uuid:
            rec += uuid.UUID(defect_uuid).bytes_le + struct.pack('<d', oa)
        out.append(rec)
    return b''.join(out)


GUID_RE = re.compile(r'[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}')
