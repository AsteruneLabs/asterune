#!/usr/bin/env python3
"""Makes the loops running water sounds with (`assets/sounds/water`).

    python3 dev/tools/water/sounds.py            # from engine

Water is heard by the air it traps: each bubble rings at a pitch its size
sets, dying away faster the smaller it is and rising as it nears the surface
(van den Doel, "Physically based models for liquid sounds"). A loop is many of
them over noise shaped like the roar of broken water. Both go round: the noise
is made from its spectrum, and a bubble that outlasts the end carries on at the
start, so there is no seam. Needs numpy and ffmpeg.
"""

import pathlib
import subprocess

import numpy as np

RATE = 44100
OUT = pathlib.Path(__file__).resolve().parents[3] / "assets/sounds/water"


def shaped_noise(rng, seconds, points):
    """Noise as loud at each frequency as `points` say, in (Hz, dB)."""
    count = int(seconds * RATE)
    spectrum = np.fft.rfft(rng.standard_normal(count))
    hertz = np.maximum(np.fft.rfftfreq(count, 1 / RATE), 1.0)
    at, level = np.array(points, float).T
    spectrum *= 10 ** (np.interp(np.log(hertz), np.log(at), level) / 20)
    noise = np.fft.irfft(spectrum, count)
    return noise / np.sqrt(np.mean(noise**2))


def swell(rng, seconds, fastest, depth):
    """A level that wanders by `depth` dB, no faster than `fastest` Hz."""
    count = int(seconds * RATE)
    spectrum = np.zeros(count // 2 + 1, complex)
    last = max(int(fastest * seconds), 1) + 1
    spectrum[1:last] = rng.standard_normal(last - 1) + 1j * rng.standard_normal(last - 1)
    wander = np.fft.irfft(spectrum, count)
    return 10 ** (wander / max(np.std(wander), 1e-9) * depth / 20)


def bubbles(rng, seconds, each_second, smallest, largest, rising):
    """Bubbles between two radii in millimetres; there are more small ones."""
    count = int(seconds * RATE)
    out = np.zeros(count)
    for _ in range(int(each_second * seconds)):
        radius = smallest * (largest / smallest) ** (rng.random() ** 1.6) * 1e-3
        pitch = 3.0 / radius
        decay = 0.13 / radius + 0.0072 * radius**-1.5
        length = min(int(RATE * 7 / decay), count)
        t = np.arange(length) / RATE
        climb = decay * rising * rng.random() ** 3
        ring = np.sin(2 * np.pi * pitch * t * (1 + 0.5 * climb * t)) * np.exp(-decay * t)
        ring *= np.minimum(t * RATE / 24, 1.0)
        ring *= rng.random() ** 3 * (radius * 1e3) ** 1.2
        np.add.at(out, (rng.integers(count) + np.arange(length)) % count, ring)
    return out / np.sqrt(np.mean(out**2))


def river(rng):
    seconds = 12.0
    wash = shaped_noise(rng, seconds, [(60, -40), (250, -16), (500, -4), (1100, 0), (2600, -7), (6000, -20), (14000, -42)])
    near = bubbles(rng, seconds, 260, 1.1, 7.0, 0.10) * swell(rng, seconds, 1.4, 2.0)
    deep = bubbles(rng, seconds, 40, 4.0, 11.0, 0.05) * swell(rng, seconds, 0.7, 2.5)
    return wash * swell(rng, seconds, 0.8, 1.2) * 0.55 + near * 0.62 + deep * 0.30


def fall(rng):
    seconds = 12.0
    roar = shaped_noise(rng, seconds, [(30, -18), (70, -3), (180, 0), (600, -5), (1800, -9), (5000, -15), (12000, -28), (18000, -45)])
    hiss = shaped_noise(rng, seconds, [(600, -40), (2000, -8), (4500, 0), (9000, -8), (16000, -30)])
    patter = bubbles(rng, seconds, 900, 0.9, 5.0, 0.08)
    return roar * swell(rng, seconds, 1.2, 0.8) + hiss * swell(rng, seconds, 2.0, 1.0) * 0.28 + patter * 0.22


def shore(rng):
    """Two waves in: one breaks as the other drains away."""
    seconds = 14.0
    t = np.arange(int(seconds * RATE)) / RATE
    out = shaped_noise(rng, seconds, [(40, -20), (120, -6), (400, -3), (1200, -9), (5000, -24), (12000, -44)]) * 0.10
    for start, strength in [(1.0, 1.0), (7.6, 0.72)]:
        since = (t - start) % seconds
        rise = np.minimum(since / 1.3, 1.0) ** 2.2
        crash = rise * np.exp(-np.maximum(since - 1.3, 0) / 0.9)
        drain = np.minimum(since / 2.4, 1.0) ** 3 * np.exp(-np.maximum(since - 2.4, 0) / 1.7)
        out += strength * crash * shaped_noise(rng, seconds, [(40, -10), (110, 0), (500, -4), (2000, -9), (7000, -20), (15000, -40)])
        out += strength * drain * 0.42 * shaped_noise(rng, seconds, [(300, -30), (1500, -6), (4200, 0), (9000, -9), (16000, -32)])
        out += strength * drain * 0.12 * bubbles(rng, seconds, 500, 0.7, 2.6, 0.06)
    return out


def write(name, sound, level):
    """Levelled by loudness, under a ceiling of -3 dB."""
    sound = sound * 10 ** (level / 20) / np.sqrt(np.mean(sound**2))
    ceiling = 10 ** (-3.5 / 20)
    sound = np.tanh(sound / ceiling) * ceiling
    samples = (sound * 32767).astype("<i2").tobytes()
    OUT.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        ["ffmpeg", "-v", "error", "-y", "-f", "s16le", "-ar", str(RATE), "-ac", "1", "-i", "-",
         "-c:a", "libvorbis", "-q:a", "4", "-fflags", "+bitexact", "-flags:a", "+bitexact", str(OUT / f"{name}.ogg")],
        input=samples, check=True)


def main():
    write("river", river(np.random.default_rng(7)), -23)
    write("fall", fall(np.random.default_rng(11)), -21)
    write("shore", shore(np.random.default_rng(13)), -22)


if __name__ == "__main__":
    main()
