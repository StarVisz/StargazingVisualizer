"""Baut eine kleine, frei erfundene Karte rund um 50 N / 10 O, um die Standortkarte ohne echte Kartendaten zu prüfen.

Aufruf: python werkzeuge/pruefkarte-bauen.py <Katalogordner>/karte-deutschland.pmtiles

Aufbau wie die echte Datei (PMTiles 3, Vektorkacheln nach Protomaps Basemap 4). Orte und Straßen sind ausgedacht. Eine
vorhandene Datei überschreibt das Skript nie.
"""

import gzip
import json
import math
import sys
from pathlib import Path

EXTENT = 4096
MAX_ZOOM = 14
BOUNDS = (9.7, 49.85, 10.3, 50.15)


def varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        out.append(byte | (0x80 if value else 0))
        if not value:
            return bytes(out)


def field(number, wire, payload):
    head = varint(number << 3 | wire)
    return head + (varint(len(payload)) + payload if wire == 2 else varint(payload))


def zigzag(value):
    return (value << 1) ^ (value >> 63)


def geometry(kind, points):
    """kind: 1 Punkt, 2 Linie, 3 Fläche"""
    out, x, y = [], 0, 0
    body = points if kind != 3 else points[:-1]
    for index, (px, py) in enumerate(body):
        if index == 0:
            out.append(1 << 3 | 1)
        elif index == 1:
            out.append((len(body) - 1) << 3 | 2)
        out += [zigzag(px - x), zigzag(py - y)]
        x, y = px, py
    if kind == 3:
        out.append(1 << 3 | 7)
    return b"".join(varint(v) for v in out)


def layer(name, features):
    keys, values, body = [], [], b""
    for kind, points, tags in features:
        packed = b""
        for key, value in tags.items():
            if key not in keys:
                keys.append(key)
            if value not in values:
                values.append(value)
            packed += varint(keys.index(key)) + varint(values.index(value))
        body += field(2, 2, field(2, 2, packed) + field(3, 0, kind) + field(4, 2, geometry(kind, points)))
    out = field(15, 0, 2) + field(1, 2, name.encode()) + body
    out += b"".join(field(3, 2, key.encode()) for key in keys)
    for value in values:
        out += field(4, 2, field(1, 2, value.encode()) if isinstance(value, str) else field(5, 0, value))
    return field(3, 2, out + field(5, 0, EXTENT))


def world(lon, lat):
    return (lon + 180) / 360, (1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2


def box(lon, lat, width, height):
    return [(lon, lat), (lon + width, lat), (lon + width, lat - height), (lon, lat - height), (lon, lat)]


def road(points, kind, name=None):
    return ("roads", 2, points, {"kind": kind, **({"name": name} if name else {})})


FEATURES = [
    ("landuse", 3, box(9.88, 50.06, 0.07, 0.05), {"kind": "forest"}),
    ("landuse", 3, box(10.05, 50.03, 0.09, 0.04), {"kind": "forest"}),
    ("landuse", 3, box(9.985, 50.01, 0.032, 0.02), {"kind": "residential"}),
    ("landuse", 3, box(10.075, 49.975, 0.02, 0.012), {"kind": "residential"}),
    ("water", 3, box(9.93, 49.97, 0.025, 0.012), {"kind": "lake"}),
    ("water", 2, [(9.7, 49.96), (9.93, 49.965), (10.05, 49.955), (10.3, 49.98)], {"kind": "river"}),
    road([(9.7, 50.09), (9.95, 50.04), (10.3, 50.1)], "highway"),
    road([(9.7, 49.99), (9.99, 50.0), (10.085, 49.97), (10.3, 49.93)], "major_road", "Bundesstraße"),
    road([(10.0, 50.012), (10.001, 50.0), (10.004, 49.988)], "minor_road", "Sternwartenweg"),
    road([(9.985, 50.004), (10.017, 50.003)], "minor_road", "Gartenstraße"),
    road([(9.99, 49.997), (10.016, 49.995)], "minor_road", "Am Feldrain"),
    road([(10.004, 49.988), (10.02, 49.975), (10.03, 49.96)], "path", "Alter Feldweg"),
    ("places", 1, [(10.0, 50.0)], {"kind": "locality", "name": "Musterdorf", "min_zoom": 8}),
    ("places", 1, [(10.085, 49.97)], {"kind": "locality", "name": "Beispielhausen", "min_zoom": 10}),
    ("places", 1, [(9.84, 50.02)], {"kind": "locality", "name": "Neustadt an der Probe", "min_zoom": 6}),
]
for row in range(5):
    for column in range(9):
        FEATURES.append(("buildings", 3, box(9.988 + column * 0.003, 50.0085 - row * 0.0035, 0.0009, 0.0007), {"kind": "building"}))


def tile(z, x, y):
    scale = 2**z
    layers = {"earth": [(3, [(-64, -64), (4160, -64), (4160, 4160), (-64, 4160), (-64, -64)], {"kind": "earth"})]}
    for name, kind, points, tags in FEATURES:
        if name == "buildings" and z < 14:
            continue
        local = [tuple(round((w * scale - o) * EXTENT) for w, o in zip(world(*point), (x, y))) for point in points]
        if all(px < -500 for px, _ in local) or all(px > 4600 for px, _ in local):
            continue
        if all(py < -500 for _, py in local) or all(py > 4600 for _, py in local):
            continue
        if kind == 1 and not all(0 <= v < EXTENT for v in local[0]):
            continue
        layers.setdefault(name, []).append((kind, local, tags))
    return gzip.compress(b"".join(layer(name, features) for name, features in layers.items()), mtime=0)


def tile_id(z, x, y):
    total, n = sum(4**i for i in range(z)), 2**z
    d, s = 0, n // 2
    while s:
        rx, ry = int(bool(x & s)), int(bool(y & s))
        d += s * s * ((3 * rx) ^ ry)
        if not ry:
            if rx:
                x, y = n - 1 - x, n - 1 - y
            x, y = y, x
        s //= 2
    return total + d


def main():
    target = Path(sys.argv[1])
    if target.exists():
        sys.exit(f"{target} gibt es schon")
    west, south, east, north = BOUNDS
    entries = []
    for z in range(MAX_ZOOM + 1):
        (x0, y0), (x1, y1) = world(west, north), world(east, south)
        for x in range(int(x0 * 2**z), int(x1 * 2**z) + 1):
            for y in range(int(y0 * 2**z), int(y1 * 2**z) + 1):
                entries.append((tile_id(z, x, y), tile(z, x, y)))
    entries.sort()
    data, directory = b"", []
    for number, content in entries:
        directory.append((number, len(data), len(content)))
        data += content
    raw = varint(len(directory))
    previous = 0
    for number, _, _ in directory:
        raw += varint(number - previous)
        previous = number
    raw += b"".join(varint(1) for _ in directory)
    raw += b"".join(varint(length) for _, _, length in directory)
    raw += b"".join(varint(0 if index else directory[0][1] + 1) for index in range(len(directory)))
    root = gzip.compress(raw, mtime=0)
    meta = gzip.compress(json.dumps({"name": "Prüfkarte, frei erfunden", "version": "2026-01-01"}).encode(), mtime=0)
    start = 127
    parts = [(start, len(root)), (start + len(root), len(meta)), (start + len(root) + len(meta), 0)]
    parts.append((parts[2][0], len(data)))
    header = b"PMTiles\x03" + b"".join(v.to_bytes(8, "little") for part in parts for v in part)
    header += b"".join(len(directory).to_bytes(8, "little") for _ in range(3))
    header += bytes([1, 2, 2, 1, 0, MAX_ZOOM])
    header += b"".join(round(v * 1e7).to_bytes(4, "little", signed=True) for v in BOUNDS)
    header += bytes([12]) + b"".join(round(v * 1e7).to_bytes(4, "little", signed=True) for v in (10.0, 50.0))
    assert len(header) == 127
    target.write_bytes(header + root + meta + data)
    print(f"{len(directory)} Kacheln, {target.stat().st_size // 1000} KB")


main()
