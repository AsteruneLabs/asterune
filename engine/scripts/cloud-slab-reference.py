#!/usr/bin/env python3
"""Monte-Carlo reference: a uniform cloud slab of optical depth TAU, the engine's
dual-lobe phase, single-scattering albedo ~1, sun at elevation ELEV. Prints the
radiance leaving the top and bottom per view zenith/azimuth bin, in units of the
sun's normal illuminance.

The table in `cloud_light_matches_monte_carlo_slab` (render/sky/clouds.rs)
comes from `python3 cloud-slab-reference.py <tau> <elevation> 200000`. Needs
numpy. The engine's phase is Cornette-Shanks; Henyey-Greenstein is sampled
here (the asymmetry differs by about 4%)."""
import numpy as np, sys, json
rng = np.random.default_rng(1)
TAU = float(sys.argv[1]) if len(sys.argv) > 1 else 30.0
ELEV = float(sys.argv[2]) if len(sys.argv) > 2 else 50.0
N = int(sys.argv[3]) if len(sys.argv) > 3 else 400000
ALBEDO = 0.999
def hg_sample(g, u):
    s = (1 - g * g) / (1 - g + 2 * g * u)
    return np.where(np.abs(g) < 1e-4, 1 - 2 * u, (1 + g * g - s * s) / (2 * g))
def scatter(d):
    n = len(d)
    g = np.where(rng.random(n) < 0.7, 0.8, -0.2)
    ct = hg_sample(g, rng.random(n)); st = np.sqrt(np.maximum(0, 1 - ct * ct))
    ph = 2 * np.pi * rng.random(n)
    a = np.where(np.abs(d[:, 2:3]) < 0.9, np.array([[0, 0, 1.0]]), np.array([[1.0, 0, 0]]))
    u = np.cross(d, a); u /= np.linalg.norm(u, axis=1, keepdims=True)
    v = np.cross(d, u)
    return d * ct[:, None] + u * (st * np.cos(ph))[:, None] + v * (st * np.sin(ph))[:, None]
e = np.radians(ELEV)
sun = np.array([np.cos(e), 0.0, np.sin(e)])
d = np.tile(-sun, (N, 1)); z = np.full(N, TAU)
w = np.ones(N)
out_top, out_bot = [], []
alive = np.ones(N, bool)
for it in range(20000):
    idx = np.nonzero(alive)[0]
    if len(idx) == 0: break
    t = -np.log(rng.random(len(idx)))
    nz = z[idx] + d[idx, 2] * t
    top = nz > TAU; bot = nz < 0
    if top.any(): out_top.append(d[idx[top]].copy()); alive[idx[top]] = False
    if bot.any(): out_bot.append(d[idx[bot]].copy()); alive[idx[bot]] = False
    inside = ~(top | bot)
    ii = idx[inside]
    z[ii] = nz[inside]
    absorbed = rng.random(len(ii)) > ALBEDO
    alive[ii[absorbed]] = False
    ii = ii[~absorbed]
    d[ii] = scatter(d[ii])
top = np.concatenate(out_top); bot = np.concatenate(out_bot)
R, T = len(top) / N, len(bot) / N
mu0 = np.sin(e)
def radiance(dirs, sign):
    mu = sign * dirs[:, 2]
    phi = np.degrees(np.arctan2(dirs[:, 1], dirs[:, 0])) % 360
    res = {}
    zen_edges = np.radians([0, 20, 40, 60, 75, 85])
    for k in range(len(zen_edges) - 1):
        lo, hi = np.cos(zen_edges[k + 1]), np.cos(zen_edges[k])
        for a0, a1, name in [(0, 45, "sunward"), (135, 225, "away"), (67.5, 112.5, "side")]:
            sel = (mu > lo) & (mu <= hi)
            ang = np.minimum(np.abs(phi - 0), 360 - np.abs(phi - 0)) if name == "sunward" else (np.minimum(np.abs(phi - 180), 360 - np.abs(phi - 180)) if name == "away" else np.minimum(np.abs(phi - 90), np.abs(phi - 270)))
            width = {"sunward": 45, "away": 45, "side": 22.5}[name]
            sel &= ang <= width
            dOmega = (hi - lo) * np.radians(2 * width) * (1 if name != "side" else 2)
            mumean = (hi + lo) / 2
            L = sel.sum() / N * mu0 / (mumean * dOmega)
            res[f"{np.degrees(zen_edges[k]):.0f}-{np.degrees(zen_edges[k+1]):.0f} {name}"] = round(float(L), 4)
    return res
print(json.dumps({"tau": TAU, "elev": ELEV, "R": round(R, 4), "T": round(T, 4),
  "lambert_white": round(mu0 / np.pi, 4), "top": radiance(top, 1), "bottom": radiance(bot, -1)}, indent=1))
