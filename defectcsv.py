"""
CSV export of defects in the plant FS5D DataViewer layout.

One defect  -> "name,value" per line (47 defect fields, then every feature), exactly like the DataViewer export
              (cp1252, CRLF, last line ","). Checked line by line against a DataViewer CSV of the same defect.
Many defects -> one table: a header row with the same names, then one row per defect.

Field sources (defect table unless noted). Marked (?) = not verifiable yet: 0 in every sample we have.
"""
import datetime


def _f(v, dec):
    return '%.*f' % (dec, float(v or 0.0))


def _i(v):
    return str(int(v or 0))


def _g15(x):
    return float('%.15g' % float(x or 0.0))


def _image_rect(d):
    """Image bounding box (px) from the mechanical box and the resolution - same formulas as the .bin record."""
    mcx, mcy = _g15(d.get('MechanicalCenterCW')), _g15(d.get('MechanicalCenterDW'))
    ml, mt = _g15(d.get('MechanicalBoundingBoxLeft')), _g15(d.get('MechanicalBoundingBoxTop'))
    mw, mL = _g15(d.get('MechanicalBoundingBoxWidth')), _g15(d.get('MechanicalBoundingBoxLength'))
    rx, ry = _g15(d.get('ResolutionCW')), _g15(d.get('ResolutionDW'))
    cx, cy = float(d.get('ImageCenterCW') or 0), float(d.get('ImageCenterDW') or 0)
    if not (rx and ry):
        return cx, cy, 0.0, 0.0
    return cx - (mcx - ml) / rx, cy + (mt - mcy) * (1 / ry), mw / rx, mL * (1 / ry)


def _dt(d):
    s = d.get('Time') or ''
    return s.replace('-', '.') if s else ''


def head_fields(d, fb):
    """[(label, text)] for the 47 defect fields of the DataViewer export."""
    il, it, iw, ih = _image_rect(d)
    pr = int(d.get('Priority') or 0)
    tn = d.get('TypeName') or ''
    dt = _dt(d)
    mcx, mcy = float(d.get('MechanicalCenterCW') or 0), float(d.get('MechanicalCenterDW') or 0)
    return [
        ('Date and Time', dt), ('Date', dt[:10]), ('Time', dt[11:]),
        ('Side', _i(d.get('Side'))), ('Bank', _i(d.get('Bank'))), ('Camera', _i(d.get('Camera'))), ('Type', _i(d.get('Type'))),
        ('Panel UUID', (d.get('PanelUUID') or '').lower()), ('Defect UUID', (d.get('UUID') or '').lower()),
        ('Camera Bank ID', _f(d.get('Reserved3'), 3)), ('Camera ID', _f(d.get('Reserved4'), 3)),          # (?)
        ('Mechanical Pos. CD', _f(mcx, 2)), ('Mechanical Pos. MD', _f(mcy, 2)),
        ('Mechanical B.Box Left', _f(d.get('MechanicalBoundingBoxLeft'), 2)), ('Mechanical B.Box Top', _f(d.get('MechanicalBoundingBoxTop'), 2)),
        ('Material Pos. CD', _f(d.get('MaterialCenterCW'), 2)), ('Material Pos. MD', _f(d.get('MaterialCenterDW'), 2)),
        ('Material B.Box Left', _f(float(d.get('MechanicalBoundingBoxLeft') or 0) - mcx, 2)),
        ('Material B.Box Top', _f(float(d.get('MechanicalBoundingBoxTop') or 0) - mcy, 2)),
        ('Width', _f(d.get('MechanicalBoundingBoxWidth'), 2)), ('Length', _f(d.get('MechanicalBoundingBoxLength'), 2)),
        ('Area', _f(d.get('MechanicalArea'), 2)), ('Diagonal', _f(d.get('MechanicalDiagonal'), 2)),
        ('Type Name', '(T %d / %d) %s' % (pr & 0xffff, pr >> 16, tn) if pr else tn),      # Priority = T no. / group
        ('Type ID', (d.get('TypeUUID') or '').lower()), ('Class Name', d.get('ClassName') or ''),
        ('Class ID', (d.get('ClassUUID') or '').lower()),
        ('Image Center CD', _f(d.get('ImageCenterCW'), 2)), ('Image Center MD', _f(d.get('ImageCenterDW'), 2)),
        ('Image B.Box Left', _f(il, 2)), ('Image B.Box Top', _f(it, 2)), ('Image B.Box Width', _f(iw, 2)),
        ('Image B.Box Length', _f(ih, 2)), ('Image Area', _f(d.get('ImageArea'), 2)), ('Image Diagonal', _f(d.get('ImageDiagonal'), 2)),
        ('Channel', _i(d.get('Channel'))),
        ('Generator', (fb or {}).get('name') or ''), ('Feature Set UUID', ((fb or {}).get('type_guid') or '').lower()),
        ('Resolution CD', _f(d.get('ResolutionCW'), 3)), ('Resolution MD', _f(d.get('ResolutionDW'), 3)),
        ('Flags', _i(d.get('Flags'))), ('No.', _i(d.get('BlobId'))), ('No0', _i(d.get('BlobId0'))),
        ('Sensitivity Area', _i(d.get('RegionId'))),                                       # (?)
        ('Quality-relevant', _i(d.get('QualityRelevant'))), ('Reject', _i(d.get('ExceedsQuality'))),   # Reject (?)
        ('Angle aligned BBox', _f(d.get('TiltedSizeAngle'), 3)),                             # (?)
    ]


def feature_labels(fb, names_list):
    """Names and decimals for the values of a feature block.
    names_list = active name list from Settings: {'names': {idx: name}, 'offset': n|None, 'decimals': {idx: d}}."""
    vals = fb['values'] if fb else []
    if not names_list or not (fb and fb.get('name') in ('FS5D-ImageBlobber', '')):
        pre = (fb or {}).get('name') or 'Feature'
        return [('%s #%d' % (pre, k), None) for k in range(len(vals))]
    names = {int(k): v for k, v in names_list['names'].items()}
    dec = {int(k): v for k, v in (names_list.get('decimals') or {}).items()}
    off = names_list.get('offset')
    if off is None:
        off = max(0, max(names) + 1 - len(vals)) if names else 0
    return [(names.get(k + off, '#%d' % k), dec.get(k + off)) for k in range(len(vals))]


def _fv(v, dec):
    if dec is None:                       # decimals unknown (name list without values): full precision
        return repr(float(v))
    return '%.*f' % (dec, v)


def _esc(s):
    s = str(s)
    return '"' + s.replace('"', '""') + '"' if any(c in s for c in ',"\r\n') else s


def single_csv(d, fb, names_list):
    lines = ['%s,%s' % (k, v) for k, v in head_fields(d, fb)]
    if fb:
        for (name, dec), v in zip(feature_labels(fb, names_list), fb['values']):
            lines.append('%s,%s' % (name, _fv(v, dec)))
    lines.append(',')
    return ('\r\n'.join(lines) + '\r\n').encode('cp1252', 'replace')


def table_csv(items, names_list):
    """items = [(defect row dict, feature block or None)] -> one header row + one row per defect."""
    head_names = [k for k, _ in head_fields({}, None)]
    # feature columns: the image-defect block (named), plus the optical "Profile Data" block when present
    cols, seen = [], set()
    for d, fb in items:
        if fb and (fb.get('name'), len(fb['values'])) not in seen:
            seen.add((fb.get('name'), len(fb['values'])))
            cols.append((fb.get('name'), len(fb['values']), feature_labels(fb, names_list)))
    out = [','.join(_esc(x) for x in head_names + [lab for _, _, labs in cols for lab, _ in labs])]
    for d, fb in items:
        row = [_esc(v) for _, v in head_fields(d, fb)]
        for name, n, labs in cols:
            if fb and fb.get('name') == name and len(fb['values']) == n:
                row += [_fv(v, dec) for (lab, dec), v in zip(labs, fb['values'])]
            else:
                row += [''] * n
        out.append(','.join(row))
    return ('\r\n'.join(out) + '\r\n').encode('cp1252', 'replace')


def csv_decimals(text):
    """Decimals of each value line of a DataViewer CSV export, by line number (for the same layout on export)."""
    dec, n = {}, 0
    for line in text.splitlines():
        if ',' not in line.strip():
            continue
        name, val = line.strip().rsplit(',', 1)
        if not name.strip():
            continue
        v = val.strip()
        try:
            float(v)
            dec[n] = len(v.split('.')[1]) if '.' in v else 0
        except ValueError:
            pass
        n += 1
    return dec
