"""
Pure-Python reader for MySQL 5.0 MyISAM tables (.frm + .MYI + .MYD).
No MySQL server needed. Read-only: files are opened 'rb' and never modified.

Supported column types (all the ones used by the ISRA FS5D database):
  INT, BIGINT, DOUBLE, DATETIME, VARCHAR, CHAR, LONGBLOB/BLOB/TEXT
plus TINYINT/SMALLINT/MEDIUMINT/FLOAT/DATE/TIME/TIMESTAMP/YEAR for safety.
Row formats: static (fixed) and dynamic. Compressed (myisampack) is not supported.
"""
import os, struct, mmap, datetime, array

# ---- enum_field_types ----
T_DECIMAL, T_TINY, T_SHORT, T_LONG, T_FLOAT, T_DOUBLE, T_NULL, T_TIMESTAMP, \
    T_LONGLONG, T_INT24, T_DATE, T_TIME, T_DATETIME, T_YEAR, T_NEWDATE, T_VARCHAR = range(16)
T_NEWDECIMAL, T_ENUM, T_SET, T_TINY_BLOB, T_MEDIUM_BLOB, T_LONG_BLOB, T_BLOB, \
    T_VAR_STRING, T_STRING = 246, 247, 248, 249, 250, 251, 252, 253, 254

TYPE_NAMES = {T_TINY: 'TINYINT', T_SHORT: 'SMALLINT', T_LONG: 'INT', T_FLOAT: 'FLOAT',
              T_DOUBLE: 'DOUBLE', T_TIMESTAMP: 'TIMESTAMP', T_LONGLONG: 'BIGINT',
              T_INT24: 'MEDIUMINT', T_DATE: 'DATE', T_TIME: 'TIME', T_DATETIME: 'DATETIME',
              T_YEAR: 'YEAR', T_NEWDATE: 'DATE', T_VARCHAR: 'VARCHAR', T_STRING: 'CHAR',
              T_VAR_STRING: 'VARCHAR', T_BLOB: 'BLOB', T_TINY_BLOB: 'TINYBLOB',
              T_MEDIUM_BLOB: 'MEDIUMBLOB', T_LONG_BLOB: 'LONGBLOB', T_DECIMAL: 'DECIMAL',
              T_NEWDECIMAL: 'DECIMAL'}

# FIELDFLAG bits (pack_flag in .frm)
FF_DECIMAL = 1; FF_NUMBER = 2; FF_INTERVAL = 256; FF_BITFIELD = 512
FF_BLOB = 1024; FF_MAYBE_NULL = 32768

# MyISAM column types (en_fieldtype)
F_NORMAL, F_SKIP_ENDSPACE, F_SKIP_PRESPACE, F_SKIP_ZERO, F_BLOB = 0, 1, 2, 3, 4
F_VARCHAR = 8
HA_OPTION_PACK_RECORD = 1
HA_OPTION_COMPRESS_RECORD = 4
PTR_SIZE = 8  # portable_sizeof_char_ptr


class Column:
    __slots__ = ('name', 'type', 'length', 'offset', 'pack_flag', 'charset',
                 'nullable', 'null_byte', 'null_mask', 'pack_len', 'unsigned',
                 'decimals', 'interval')

    @property
    def is_blob(self):
        return self.type in (T_BLOB, T_TINY_BLOB, T_MEDIUM_BLOB, T_LONG_BLOB)

    @property
    def is_binary(self):
        return self.charset == 63

    @property
    def is_numeric(self):
        return self.type in (T_TINY, T_SHORT, T_LONG, T_FLOAT, T_DOUBLE, T_LONGLONG, T_INT24, T_YEAR)

    def sql_type(self):
        n = TYPE_NAMES.get(self.type, 'TYPE%d' % self.type)
        if self.type in (T_VARCHAR, T_STRING, T_VAR_STRING):
            div = 3 if self.charset == 33 else 1
            n += '(%d)' % (self.length // div)
        if self.is_numeric and self.unsigned and self.type not in (T_FLOAT, T_DOUBLE):
            n += ' UNSIGNED'
        return n


def _frm_parse(path):
    d = open(path, 'rb').read()
    if d[:2] != b'\xfe\x01':
        raise ValueError('%s: not a .frm file' % path)
    u2 = lambda o: struct.unpack_from('<H', d, o)[0]
    u4 = lambda o: struct.unpack_from('<I', d, o)[0]
    names_len = u2(4)
    reclen = u2(16)
    db_opts = u2(30)
    mysql_ver = u4(51)
    pos = u4(64 + names_len)
    fi = d[pos:pos + 288]
    g = lambda o: struct.unpack_from('<H', fi, o)[0]
    nfields, screens = g(258), g(260)
    n_length, int_count, int_length = g(268), g(270), g(274)
    base = pos + 288 + screens
    names_off = base + nfields * 17
    names = d[names_off:names_off + n_length]
    sep = names[0:1]
    fnames = names[1:].split(sep)[:nfields]
    # interval (enum/set) value lists
    intervals = []
    if int_count:
        blob = d[names_off + n_length:names_off + n_length + int_length]
        i = 0
        while len(intervals) < int_count and i < len(blob):
            s = blob[i:i + 1]
            j = blob.index(b'\x00', i)
            intervals.append([x.decode('utf8', 'replace') for x in blob[i + 1:j].split(s)[:-1]])
            i = j + 1
    # record defaults (to learn null byte count)
    record_offset = u2(6) + (u2(14) if u2(14) != 0xffff else u4(47))
    null_bit_pos = 0 if (db_opts & HA_OPTION_PACK_RECORD) else 1
    cols = []
    nb = null_bit_pos
    for i in range(nfields):
        s = d[base + i * 17:base + i * 17 + 17]
        c = Column()
        c.name = fnames[i].decode('utf8', 'replace')
        c.length = struct.unpack_from('<H', s, 3)[0]
        c.offset = (s[5] | s[6] << 8 | s[7] << 16) - 1
        c.pack_flag = struct.unpack_from('<H', s, 8)[0]
        intv = s[12]
        c.type = s[13]
        c.charset = s[14] | (s[11] << 8)
        c.nullable = bool(c.pack_flag & FF_MAYBE_NULL)
        c.unsigned = not (c.pack_flag & FF_DECIMAL)
        c.decimals = (c.pack_flag >> 8) & 31
        c.pack_len = (c.pack_flag >> 3) & 15
        c.interval = intervals[intv - 1] if intv and intv <= len(intervals) else None
        if c.nullable:
            c.null_byte, c.null_mask = nb >> 3, 1 << (nb & 7)
            nb += 1
        else:
            c.null_byte, c.null_mask = 0, 0
        cols.append(c)
    return dict(columns=cols, reclength=reclen, db_options=db_opts,
                mysql_version=mysql_ver, engine_type=d[3])


def _myi_parse(path):
    with open(path, 'rb') as f:
        hdr = f.read(24)
        if hdr[:4] != b'\xfe\xfe\x07\x01':
            raise ValueError('%s: not a MyISAM index' % path)
        options, header_length, state_len, base_len, base_pos = struct.unpack_from('>HHHHH', hdr, 4)
        f.seek(0)
        h = f.read(header_length)
    records, deleted = struct.unpack_from('>QQ', h, 24 + 4)
    data_file_length = struct.unpack_from('>Q', h, 24 + 4 + 40)[0]
    b = base_pos
    reclength, pack_reclength, min_pack, max_pack, min_block, fields, pack_fields = \
        struct.unpack_from('>IIIIIII', h, b + 44)
    rec_reflength = h[b + 72]
    pack_bits, blobs = struct.unpack_from('>HH', h, b + 76)
    rec = []
    p = header_length - fields * 7
    for i in range(fields):
        t, ln, nbit, npos = struct.unpack_from('>HHBH', h, p + i * 7)
        rec.append((t, ln))
    return dict(options=options, records=records, deleted=deleted,
                data_file_length=data_file_length, reclength=reclength,
                pack_reclength=pack_reclength, fields=fields, pack_bits=pack_bits,
                blobs=blobs, recinfo=rec)


class Table:
    def __init__(self, folder, name):
        self.name = name
        base = os.path.join(folder, name)
        frm = _frm_parse(base + '.frm')
        self.columns = frm['columns']
        self.mysql_version = frm['mysql_version']
        self.reclength = frm['reclength']
        self.myi = _myi_parse(base + '.MYI')
        self.options = self.myi['options']
        if self.options & HA_OPTION_COMPRESS_RECORD:
            raise ValueError('compressed (myisampack) tables are not supported')
        self.dynamic = bool(self.options & HA_OPTION_PACK_RECORD)
        self.recinfo = self.myi['recinfo']
        self.n_rows = self.myi['records']
        self.myd_path = base + '.MYD'
        self.myd_size = os.path.getsize(self.myd_path)
        self._f = None
        self._mm = None
        self._offsets = None
        if not self.dynamic:
            self.stride = self.myi['pack_reclength']
            if self.stride < self.reclength:
                self.stride = self.reclength
            # static tables store all rows; deleted rows are skipped
            self._static_slots = self.myd_size // self.stride if self.stride else 0
        self.col_index = {c.name: i for i, c in enumerate(self.columns)}

    # ---------- low-level file access ----------
    @property
    def mm(self):
        if self._mm is None:
            self._f = open(self.myd_path, 'rb')
            if self.myd_size:
                self._mm = mmap.mmap(self._f.fileno(), 0, access=mmap.ACCESS_READ)
            else:
                self._mm = b''
        return self._mm

    def close(self):
        if self._mm is not None and not isinstance(self._mm, bytes):
            self._mm.close()
        if self._f:
            self._f.close()
        self._mm = self._f = None

    # ---------- dynamic rows ----------
    def _block(self, pos):
        """Return (type, rec_len, data_len, block_len, header_len, next_pos)."""
        mm = self.mm
        t = mm[pos]
        u2 = lambda o: (mm[o] << 8) | mm[o + 1]
        u3 = lambda o: (mm[o] << 16) | (mm[o + 1] << 8) | mm[o + 2]
        u4 = lambda o: struct.unpack_from('>I', mm, o)[0]
        u8 = lambda o: struct.unpack_from('>Q', mm, o)[0]
        if t == 0:
            return (0, 0, 0, u3(pos + 1), 20, None)
        if t == 1:
            n = u2(pos + 1); return (1, n, n, n, 3, None)
        if t == 2:
            n = u3(pos + 1); return (2, n, n, n, 4, None)
        if t == 3:
            n = u2(pos + 1); return (3, n, n, n + mm[pos + 3], 4, None)
        if t == 4:
            n = u3(pos + 1); return (4, n, n, n + mm[pos + 4], 5, None)
        if t == 5:
            n = u2(pos + 3); return (5, u2(pos + 1), n, n, 13, u8(pos + 5))
        if t == 6:
            n = u3(pos + 4); return (6, u3(pos + 1), n, n, 15, u8(pos + 7))
        if t == 7:
            n = u2(pos + 1); return (7, 0, n, n, 3, None)
        if t == 8:
            n = u3(pos + 1); return (8, 0, n, n, 4, None)
        if t == 9:
            n = u2(pos + 1); return (9, 0, n, n + mm[pos + 3], 4, None)
        if t == 10:
            n = u3(pos + 1); return (10, 0, n, n + mm[pos + 4], 5, None)
        if t == 11:
            n = u2(pos + 1); return (11, 0, n, n, 11, u8(pos + 3))
        if t == 12:
            n = u3(pos + 1); return (12, 0, n, n, 12, u8(pos + 4))
        if t == 13:
            n = u3(pos + 5); return (13, u4(pos + 1), n, n, 16, u8(pos + 8))
        raise ValueError('%s: bad block type %d at %d' % (self.name, t, pos))

    @staticmethod
    def _blocksize(hlen, block_len):
        # header + data, rounded up to MI_DYN_ALIGN_SIZE (4)
        return (hlen + block_len + 3) & ~3

    def _build_offsets(self):
        """Scan the .MYD once and collect the start offset of every live row."""
        offs = array.array('Q')
        if not self.dynamic:
            mm = self.mm
            st = self.stride
            for i in range(self._static_slots):
                if mm[i * st] != 0:
                    offs.append(i * st)
            self._offsets = offs
            return
        pos, end = 0, self.myd_size
        first_types = (1, 2, 3, 4, 5, 6, 13)
        while pos < end:
            t, rl, dl, bl, hl, nxt = self._block(pos)
            if t in first_types:
                offs.append(pos)
            if t == 0:
                pos += bl
            else:
                pos += self._blocksize(hl, bl)
        self._offsets = offs                     # in memory only, no cache file

    @property
    def offsets(self):
        if self._offsets is None:
            self._build_offsets()
        return self._offsets

    def row_count(self):
        return len(self.offsets)

    def _read_dynamic(self, pos):
        mm = self.mm
        t, rec_len, dl, bl, hl, nxt = self._block(pos)
        if rec_len == dl:
            return bytes(mm[pos + hl:pos + hl + dl])
        parts = [mm[pos + hl:pos + hl + dl]]
        got = dl
        while got < rec_len and nxt is not None:
            t, _, dl, bl, hl, nxt2 = self._block(nxt)
            parts.append(mm[nxt + hl:nxt + hl + dl])
            got += dl
            nxt = nxt2
        return b''.join(parts)[:rec_len]

    def _first_block(self, pos):
        t, rec_len, dl, bl, hl, nxt = self._block(pos)
        return bytes(self.mm[pos + hl:pos + hl + dl])

    def _unpack_dynamic(self, packed, upto=None):
        """Undo _mi_rec_pack(); return (record_bytes, blobs dict offset->bytes).
        If upto is given, stop once record bytes [0, upto) are filled."""
        rec = bytearray(self.reclength)
        blobs = {}
        pack_bits = self.myi['pack_bits']
        flags = packed[:pack_bits]
        p = pack_bits
        o = 0
        bit, fidx = 1, 0
        for typ, ln in self.recinfo:
            if upto is not None and o >= upto:
                break
            if typ == F_NORMAL:
                rec[o:o + ln] = packed[p:p + ln]; p += ln
            elif typ == F_VARCHAR:
                if ln - 1 < 256:
                    n = packed[p]; rec[o] = n; p += 1; plen = 1
                else:
                    n = packed[p]
                    if n == 255:
                        n = (packed[p + 1] << 8) | packed[p + 2]; p += 3
                    else:
                        p += 1
                    rec[o:o + 2] = struct.pack('<H', n); plen = 2
                rec[o + plen:o + plen + n] = packed[p:p + n]; p += n
            else:
                isset = flags[fidx] & bit if fidx < len(flags) else 0
                if typ == F_BLOB:
                    sl = ln - PTR_SIZE
                    if isset:
                        blobs[o] = b''
                    else:
                        n = int.from_bytes(packed[p:p + sl], 'little')
                        rec[o:o + sl] = packed[p:p + sl]; p += sl
                        blobs[o] = packed[p:p + n]; p += n
                elif typ == F_SKIP_ZERO:
                    if not isset:
                        rec[o:o + ln] = packed[p:p + ln]; p += ln
                elif typ in (F_SKIP_ENDSPACE, F_SKIP_PRESPACE):
                    if isset:
                        if ln > 255 and packed[p] & 128:
                            n = (packed[p] & 127) + (packed[p + 1] << 7); p += 2
                        else:
                            n = packed[p]; p += 1
                        data = packed[p:p + n]; p += n
                        pad = b' ' * (ln - n)
                        rec[o:o + ln] = (data + pad) if typ == F_SKIP_ENDSPACE else (pad + data)
                    else:
                        rec[o:o + ln] = packed[p:p + ln]; p += ln
                else:
                    rec[o:o + ln] = packed[p:p + ln]; p += ln
                bit <<= 1
                if bit >= 256:
                    bit = 1; fidx += 1
            o += ln
        return rec, blobs

    # ---------- public row access ----------
    def raw_row(self, i):
        off = self.offsets[i]
        if self.dynamic:
            return self._unpack_dynamic(self._read_dynamic(off))
        return self.mm[off:off + self.reclength], None

    def row(self, i, blob_mode='size', columns=None):
        """Decode row i. blob_mode: 'size' -> int length, 'bytes' -> raw bytes."""
        rec, blobs = self.raw_row(i)
        cols = self.columns if columns is None else [self.columns[k] for k in columns]
        return [decode_field(c, rec, blobs, blob_mode) for c in cols]

    def row_prefix(self, i, columns):
        """Fast decode of a few leading (non-blob) columns, reading only the first block."""
        cols = [self.columns[k] for k in columns]
        if not self.dynamic:
            rec = self.mm[self.offsets[i]:self.offsets[i] + self.reclength]
            return [decode_field(c, rec, None) for c in cols]
        upto = max(c.offset + max(c.length, 8) for c in cols) + 1
        try:
            rec, blobs = self._unpack_dynamic(self._first_block(self.offsets[i]), upto)
        except (IndexError, ValueError):
            return self.row(i, columns=columns)
        return [decode_field(c, rec, blobs) for c in cols]

    def rows(self, start, count, blob_mode='size', columns=None):
        n = self.row_count()
        return [self.row(i, blob_mode, columns) for i in range(start, min(n, start + count))]

    def iter_rows(self, blob_mode='size', columns=None):
        for i in range(self.row_count()):
            yield self.row(i, blob_mode, columns)


def decode_field(c, rec, blobs, blob_mode='size'):
    if c.nullable and rec[c.null_byte] & c.null_mask:
        return None
    o = c.offset
    t = c.type
    if t == T_LONG:
        return struct.unpack_from('<I' if c.unsigned else '<i', rec, o)[0]
    if t == T_DOUBLE:
        return struct.unpack_from('<d', rec, o)[0]
    if t == T_LONGLONG:
        return struct.unpack_from('<Q' if c.unsigned else '<q', rec, o)[0]
    if t in (T_VARCHAR, T_VAR_STRING):
        if c.length < 256:
            n = rec[o]; s = bytes(rec[o + 1:o + 1 + n])
        else:
            n = struct.unpack_from('<H', rec, o)[0]; s = bytes(rec[o + 2:o + 2 + n])
        return s if c.is_binary else s.decode('utf8', 'replace')
    if t == T_STRING:
        if c.interval is not None and (c.pack_flag & FF_INTERVAL):
            v = int.from_bytes(rec[o:o + c.pack_len], 'little')
            return c.interval[v - 1] if 0 < v <= len(c.interval) else ''
        s = bytes(rec[o:o + c.length])
        return s if c.is_binary else s.decode('utf8', 'replace').rstrip(' ')
    if c.is_blob:
        data = blobs.get(o) if blobs is not None else None
        if data is None:
            data = b''
        if blob_mode == 'bytes':
            return bytes(data)
        return len(data)
    if t == T_DATETIME:
        v = struct.unpack_from('<Q', rec, o)[0]
        if v == 0:
            return '0000-00-00 00:00:00'
        d, tm = divmod(v, 1000000)
        return '%04d-%02d-%02d %02d:%02d:%02d' % (d // 10000, d // 100 % 100, d % 100,
                                                  tm // 10000, tm // 100 % 100, tm % 100)
    if t == T_TINY:
        return struct.unpack_from('<B' if c.unsigned else '<b', rec, o)[0]
    if t == T_SHORT:
        return struct.unpack_from('<H' if c.unsigned else '<h', rec, o)[0]
    if t == T_INT24:
        v = int.from_bytes(rec[o:o + 3], 'little')
        return v if c.unsigned or v < 0x800000 else v - 0x1000000
    if t == T_FLOAT:
        return struct.unpack_from('<f', rec, o)[0]
    if t == T_NEWDATE:
        v = int.from_bytes(rec[o:o + 3], 'little')
        return '%04d-%02d-%02d' % (v >> 9, (v >> 5) & 15, v & 31)
    if t == T_TIME:
        v = int.from_bytes(rec[o:o + 3], 'little', signed=True)
        sg = '-' if v < 0 else ''; v = abs(v)
        return '%s%02d:%02d:%02d' % (sg, v // 10000, v // 100 % 100, v % 100)
    if t == T_TIMESTAMP:
        v = struct.unpack_from('<I', rec, o)[0]
        return datetime.datetime.fromtimestamp(v).strftime('%Y-%m-%d %H:%M:%S') if v else '0000-00-00 00:00:00'
    if t == T_YEAR:
        return 1900 + rec[o] if rec[o] else 0
    return '<type %d>' % t


def list_tables(folder):
    return sorted(f[:-4] for f in os.listdir(folder) if f.lower().endswith('.frm'))
