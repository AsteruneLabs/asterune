# Water test places

Scenes for the water surface: one showcase to look at, and five test places
built to expose specific defects rather than to look good.

Run one with the sandbox example, from `engine`:

```sh
ASTERUNE_ENGINE_SCRIPT=dev/places/water/00-showcase.astra \
  cargo run --release -p asterune-engine --example sandbox 15
```

The argument after `sandbox` becomes `game.Name`, which every scene reads as its
`ClockTime` — so the same shot sweeps from dawn to night — except `04-waves.astra`,
where it is the `WaveSize` instead.

Deterministic captures work exactly as they do for `../lighting`
(`ASTERUNE_CAPTURE_PATH`, `ASTERUNE_CAPTURE_VIEW`, `ASTERUNE_CAPTURE_HIDE_UI`,
`ASTERUNE_CAPTURE_DISABLE_FORCEFIELD`); see that README for the full list.

## The scenes

| Scene | What it is for |
| --- | --- |
| `00-showcase.astra` | The walk-through. A promenade with a water set piece on each side — graded shallows, a trench, a colonnaded reflecting pool, a pool raked by bridge shadows, a sealed lamp-lit grotto, a three-level cascade — and open sea at the far end with a beach you can walk down until the camera goes under. Start here. |
| `01-depth-and-shore.astra` | Depth, shoreline and caustics. One bay whose bed runs from dry sand to thirty studs, so a single frame contains the whole absorption curve. Plus a sandbar that makes the gradient reverse mid-bay, boulders through the waterline, a headland shadowing the shallows, and a jetty on stilts. |
| `02-reflections.astra` | Both ends of the Fresnel curve. A 400-stud canal seen at a few degrees, with a colonnade of saturated pillars along each bank that a missing reflection cannot hide; a height ladder that walks a reflected sphere out past where the screen-space march gives up; and a dark deep pool beside a pale shallow pan at the same water level, which must resolve to opposite answers. |
| `03-shadow-and-light.astra` | Water lit like everything else. A colonnade and a bridge raking shadows across a pool, a sealed indoor pool with no sky to reflect, and a night dock lit only by point, spot and surface lights. Use ClockTime ~7 for raking shadows and 0 for the dock. |
| `04-waves.astra` | The swell, from glass to storm — `game.Name` is the `WaveSize`. Sweep 0.02 / 0.15 / 0.45 / 0.9 / 1.4 and watch the crests narrow, the whitecaps come in, and the still-water level *not* drift (the banded gauge post is there to be read). Also the only scene big enough to exercise the coarsest water grid. |
| `05-underwater.astra` | The view from underneath: total internal reflection and Snell's window overhead, caustics playing over a sunken colonnade, and an absorption ramp that runs from four studs down to forty. Shoot it from inside the water, e.g. `ASTERUNE_CAPTURE_VIEW="0,-14,60:0,12,52"`. |

## What each part of the surface is supposed to do

Worth having in mind when judging a frame, because several of these are quiet
failures that look plausible until compared against the case that exposes them.

- **Colour comes from per-channel absorption.** Red is gone within a couple of
  studs, green over tens, blue over hundreds. Shallows should stay clear enough
  to read the bed; depth should slide through turquoise into blue-green. If a
  whole lake is one flat colour regardless of how deep it is, the extinction has
  collapsed to a single scalar.
- **Reflection is Fresnel-weighted, not constant.** Looked straight down at, the
  surface is nearly transparent; at a grazing angle it is nearly a mirror. Both
  ends have to be right, which is why `02` puts them in one frame.
- **Foam is surf.** A narrow, broken band that follows depth rather than the
  part's outline, and softens the seam where the surface meets anything standing
  in it. A solid white sheet over every shallow means the band is too wide or
  its noise too weak; a razor line at the waterline means there is no foam at all.
- **Caustics are focused sunlight.** They brighten the bed by darkening the rest
  of it, fade with depth, and stop inside a shadow — because the sunlight making
  them is what the shadow blocks.
- **Everything is band-limited by footprint.** Ripple octaves, foam texture and
  caustic filaments all fade out once a pixel covers more of the surface than
  they are wide. Any crawling speckle, dashing or streaking at distance or at a
  grazing angle is a level-of-detail bug, not a look.
