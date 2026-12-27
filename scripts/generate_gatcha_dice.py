# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

"""Regenerate the pixel-art Gacha dice sprite sheets (not part of any build).

    python scripts/generate_gatcha_dice.py static/pic

Requires numpy and Pillow. Writes static/pic/gatcha-dice-{light,dark,blue}.png
(53 frames of 32x32 in one horizontal strip) and gatcha-dice.json in the
Aseprite "array" JSON layout with frame tags idle, tumble and settle-1..6.
static/gatcha-dice.js carries the same frame table; a hand-drawn Aseprite
export with identical tags, frame size and durations can replace the PNGs.
The frames come from a tiny ray marcher over a rounded cube, quantized to a
four-tone palette with a 1px outline.
"""
import json
import math
import sys
from pathlib import Path

import numpy as np
from PIL import Image

OUT = Path(sys.argv[1])
N = 32
PX_PER_UNIT = 8.2
HALF = 1.0
ROUND = 0.26

# Standard die: opposite faces sum to 7.
FACE_NORMALS = {
    1: (0, 1, 0), 6: (0, -1, 0),
    2: (1, 0, 0), 5: (-1, 0, 0),
    3: (0, 0, 1), 4: (0, 0, -1),
}
PIPS = {
    1: [(0, 0)],
    2: [(-0.5, -0.5), (0.5, 0.5)],
    3: [(-0.5, -0.5), (0, 0), (0.5, 0.5)],
    4: [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)],
    5: [(-0.5, -0.5), (0.5, -0.5), (0, 0), (-0.5, 0.5), (0.5, 0.5)],
    6: [(-0.5, -0.55), (0.5, -0.55), (-0.5, 0), (0.5, 0), (-0.5, 0.55), (0.5, 0.55)],
}
ACCENT_FACES = {1, 4}  # East-Asian dice: one and four are red.

THEMES = {
    "light": dict(
        body=["#fffdf9", "#f6ecdf", "#dcc6aa", "#b99b7b"],
        ink=["#2a211c", "#2a211c"], accent=["#d05a3f", "#a33621"],
        outline="#3a2a20"),
    "dark": dict(
        body=["#fffaf3", "#f1e4d3", "#d2b99b", "#a98d70"],
        ink=["#241c18", "#241c18"], accent=["#e06c53", "#b24733"],
        outline="#0f0c0a"),
    "blue": dict(
        body=["#35507a", "#22385a", "#172a46", "#0f1d33"],
        ink=["#f0f4f8", "#c4d2e4"], accent=["#00d2ff", "#2a9fd0"],
        outline="#00d2ff"),
}


def hexrgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


# ---------- quaternions ----------
def q_axis(axis, ang):
    a = np.asarray(axis, float)
    a = a / np.linalg.norm(a)
    s = math.sin(ang / 2)
    return np.array([math.cos(ang / 2), *(a * s)])


def q_mul(a, b):
    w1, x1, y1, z1 = a
    w2, x2, y2, z2 = b
    return np.array([
        w1 * w2 - x1 * x2 - y1 * y2 - z1 * z2,
        w1 * x2 + x1 * w2 + y1 * z2 - z1 * y2,
        w1 * y2 - x1 * z2 + y1 * w2 + z1 * x2,
        w1 * z2 + x1 * y2 - y1 * x2 + z1 * w2,
    ])


def q_mat(q):
    w, x, y, z = q / np.linalg.norm(q)
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ])


def q_from_to(u, v):
    u = np.asarray(u, float); v = np.asarray(v, float)
    d = float(np.dot(u, v))
    if d > 0.9999:
        return np.array([1.0, 0, 0, 0])
    if d < -0.9999:
        ortho = np.cross(u, [1, 0, 0])
        if np.linalg.norm(ortho) < 1e-3:
            ortho = np.cross(u, [0, 0, 1])
        return q_axis(ortho, math.pi)
    c = np.cross(u, v)
    q = np.array([1 + d, *c])
    return q / np.linalg.norm(q)


def slerp(a, b, t):
    d = float(np.dot(a, b))
    if d < 0:
        b = -b; d = -d
    d = min(1.0, d)
    th = math.acos(d)
    if th < 1e-5:
        return a
    return (math.sin((1 - t) * th) * a + math.sin(t * th) * b) / math.sin(th)


# ---------- camera ----------
ELEV = math.radians(40)
AZIM = math.radians(32)
fwd = np.array([-math.sin(AZIM) * math.cos(ELEV), -math.sin(ELEV), -math.cos(AZIM) * math.cos(ELEV)])
right = np.cross(fwd, [0, 1, 0]); right /= np.linalg.norm(right)
up = np.cross(right, fwd)
LIGHT = np.array([-0.45, 0.85, 0.5]); LIGHT /= np.linalg.norm(LIGHT)

ys, xs = np.mgrid[0:N, 0:N]
sx = (xs - N / 2 + 0.5) / PX_PER_UNIT
sy = -(ys - N / 2 + 0.5) / PX_PER_UNIT + 0.15


def sdf(p):
    q = np.abs(p) - (HALF - ROUND)
    outside = np.linalg.norm(np.maximum(q, 0), axis=-1)
    inside = np.minimum(np.max(q, axis=-1), 0)
    return outside + inside - ROUND


def render(q, squash=(1.0, 1.0), theme="light"):
    pal = THEMES[theme]
    body = [hexrgb(c) for c in pal["body"]]
    ink = [hexrgb(c) for c in pal["ink"]]
    acc = [hexrgb(c) for c in pal["accent"]]
    R = q_mat(q)
    Rinv = R.T
    sxs, sys_ = squash
    origin = (right[None, None, :] * (sx[..., None] / sxs)
              + up[None, None, :] * ((sy[..., None] + 1.0) / sys_ - 1.0)
              - fwd[None, None, :] * 4.0)
    o = origin @ Rinv.T  # into die-local space
    d = np.broadcast_to(fwd @ Rinv.T, o.shape)
    t = np.zeros((N, N))
    hit = np.zeros((N, N), bool)
    for _ in range(64):
        p = o + d * t[..., None]
        dist = sdf(p)
        hit |= dist < 1e-3
        t = np.where(hit, t, t + dist)
    p = o + d * t[..., None]
    eps = 1e-3
    n = np.stack([
        sdf(p + [eps, 0, 0]) - sdf(p - [eps, 0, 0]),
        sdf(p + [0, eps, 0]) - sdf(p - [0, eps, 0]),
        sdf(p + [0, 0, eps]) - sdf(p - [0, 0, eps]),
    ], -1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True) + 1e-9
    nw = n @ R.T  # world normal
    lam = np.clip(nw @ LIGHT, 0, 1)
    tone = np.where(lam > 0.80, 0, np.where(lam > 0.52, 1, np.where(lam > 0.22, 2, 3)))

    img = np.zeros((N, N, 4), np.uint8)
    for k in range(4):
        m = hit & (tone == k)
        img[m, :3] = body[k]
        img[m, 3] = 255

    # pips: dominant local axis decides the face
    ax = np.argmax(np.abs(p), axis=-1)
    for face, normal in FACE_NORMALS.items():
        a = int(np.argmax(np.abs(normal)))
        sgn = normal[a]
        on = hit & (ax == a) & (np.sign(p[..., a]) == sgn)
        others = [i for i in range(3) if i != a]
        u = p[..., others[0]]; v = p[..., others[1]]
        rad = 0.30 if face == 1 else 0.215
        pipmask = np.zeros((N, N), bool)
        for (pu, pv) in PIPS[face]:
            pipmask |= (u - pu * 1.1) ** 2 + (v - pv * 1.1) ** 2 < rad ** 2
        pipmask &= on & (np.abs(p[..., a]) > HALF - 0.05)
        cols = acc if face in ACCENT_FACES else ink
        lit = pipmask & (tone <= 1)
        shd = pipmask & (tone >= 2)
        img[lit, :3] = cols[0]
        img[shd, :3] = cols[1]

    # 1px outline around silhouette
    solid = img[..., 3] > 0
    pad = np.pad(solid, 1)
    neigh = pad[:-2, 1:-1] | pad[2:, 1:-1] | pad[1:-1, :-2] | pad[1:-1, 2:]
    edge = neigh & ~solid
    img[edge, :3] = hexrgb(pal["outline"])
    img[edge, 3] = 255
    return img


# ---------- animation ----------
YAW = math.radians(0)
ROLL_AXIS = np.array([0.15, 0.25, -1.0])  # rolling to the right, with wobble
Q0 = q_mul(q_axis([1, 0, 0], 0.5), q_axis([0, 1, 0], 0.6))
TUMBLE_FRAMES = 10


def tumble_q(i):
    return q_mul(q_axis(ROLL_AXIS, 2 * math.pi * i / TUMBLE_FRAMES), Q0)


def final_q(face, k):
    base = q_from_to(FACE_NORMALS[face], (0, 1, 0))
    return q_mul(q_axis([0, 1, 0], YAW + k * math.pi / 2), base)


def best_final(face):
    """Pick the yaw variant that continues the roll direction most naturally."""
    best, score = None, -9
    for k in range(4):
        qf = final_q(face, k)
        rel = q_mul(qf, np.array([Q0[0], -Q0[1], -Q0[2], -Q0[3]]))
        if rel[0] < 0:
            rel = -rel
        ang = 2 * math.acos(min(1, rel[0]))
        axis = rel[1:] / (np.linalg.norm(rel[1:]) + 1e-9)
        s = float(np.dot(axis, ROLL_AXIS / np.linalg.norm(ROLL_AXIS))) - ang * 0.15
        if s > score:
            best, score = qf, s
    return best


SETTLE_T = [0.30, 0.58, 0.80, 0.94, 1.05, 0.99, 1.0]
SETTLE_SQUASH = [(1, 1), (1.10, 0.84), (1.04, 0.94), (1, 1), (1, 1), (1, 1), (1, 1)]
SETTLE_MS = [60, 60, 70, 70, 80, 90, 120]
TUMBLE_MS = 60


def build():
    OUT.mkdir(parents=True, exist_ok=True)
    plan = []  # (tag, q, squash, duration)
    plan.append(("idle", best_final(5), (1, 1), 100))
    for i in range(TUMBLE_FRAMES):
        plan.append(("tumble", tumble_q(i), (1, 1), TUMBLE_MS))
    for face in range(1, 7):
        qf = best_final(face)
        for t, sq, ms in zip(SETTLE_T, SETTLE_SQUASH, SETTLE_MS):
            qq = slerp(Q0, qf, t) if t <= 1 else slerp(Q0, qf, t)
            plan.append((f"settle-{face}", qq, sq, ms))

    frames = []
    tags = {}
    for idx, (tag, qq, sq, ms) in enumerate(plan):
        frames.append(dict(filename=f"dice {idx}.aseprite", frame=dict(x=idx * N, y=0, w=N, h=N),
                           rotated=False, trimmed=False,
                           spriteSourceSize=dict(x=0, y=0, w=N, h=N),
                           sourceSize=dict(w=N, h=N), duration=ms))
        tags.setdefault(tag, [idx, idx])[1] = idx

    for theme in THEMES:
        sheet = np.zeros((N, N * len(plan), 4), np.uint8)
        for idx, (tag, qq, sq, ms) in enumerate(plan):
            sheet[:, idx * N:(idx + 1) * N] = render(qq, sq, theme)
        Image.fromarray(sheet, "RGBA").save(OUT / f"gatcha-dice-{theme}.png", optimize=True)

    meta = dict(app="scripts/generate_gatcha_dice.py (Aseprite array JSON layout)", version="1.0",
                image="gatcha-dice-<theme>.png", format="RGBA8888",
                size=dict(w=N * len(plan), h=N), scale="1",
                frameTags=[dict(name=k, from_=v[0], to=v[1], direction="forward")
                           for k, v in tags.items()])
    txt = json.dumps(dict(frames=frames, meta=meta), ensure_ascii=False, indent=1).replace('"from_"', '"from"')
    (OUT / "gatcha-dice.json").write_text(txt + "\n", encoding="utf-8", newline="\n")
    print("frames", len(plan), "tags", tags)


if __name__ == "__main__":
    build()
