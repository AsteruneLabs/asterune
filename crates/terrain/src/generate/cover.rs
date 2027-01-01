use asterune_core_types::terrain::TerrainMaterial as M;
use asterune_core_types::terrain::generate::Biome;
use glam::Vec2;

use super::landform::{Landforms, TUNING};

pub(super) struct Place {
    pub(super) metres: Vec2,
    pub(super) height: f32,
    pub(super) slope: f32,
    pub(super) hollow: f32,
    pub(super) flow: f32,
    pub(super) sediment: f32,
}

pub(super) fn bedrock(soil: M) -> M {
    match soil {
        M::GROUND | M::MUD => M::ROCK,
        M::SAND => M::SANDSTONE,
        rock => rock,
    }
}

pub(super) fn cover(land: &Landforms<'_>, place: &Place) -> (M, M) {
    let p = place.metres / TUNING;
    let height = place.height / TUNING;
    let n = land.noise;
    let (weights, count) = land.weights(place.metres);
    let biome = weights[..count]
        .iter()
        .enumerate()
        .map(|(at, (biome, weight))| {
            let patchy = n.layer(50 + at as u32).fbm2(p / 34.0, 3);
            (*biome, weight + patchy * 0.35)
        })
        .fold((Biome::Plains, f32::MIN), |best, next| {
            if next.1 > best.1 { next } else { best }
        })
        .0;
    let jitter = n.layer(33).fbm2(p / 26.0, 3) * 0.16;
    let slope = place.slope + jitter;
    let cliff = slope > 0.92;
    let scree = slope > 0.52;
    let patch = n.layer(31).fbm2(p / 130.0, 4);
    let altitude = (height - land.sea) / land.span.max(1.0);
    let shore = height < land.sea + 2.6 + n.layer(30).fbm2(p / 40.0, 2) * 1.8;
    let underwater = height < land.sea - 1.0;
    let stream = place.flow + jitter > 0.62;
    let (top, under) = match biome {
        Biome::Plains | Biome::Hills => {
            let top = if cliff {
                M::ROCK
            } else if slope > 0.68 || (place.sediment > 0.75 && patch > 0.1) {
                M::GROUND
            } else {
                M::GRASS
            };
            (top, M::GROUND)
        }
        Biome::Mountains => {
            let snowline = 0.36 + n.layer(32).fbm2(p / 200.0, 2) * 0.07 - place.hollow * 0.05;
            let meadow = 0.2 + jitter * 0.4;
            let top = if altitude > snowline && slope < 1.0 + place.hollow * 0.2 {
                M::SNOW
            } else if cliff {
                M::ROCK
            } else if stream || (scree && place.sediment > 0.35) {
                M::GRAVEL
            } else if altitude < meadow && !scree {
                M::GRASS
            } else if altitude < meadow + 0.14 && slope < 0.7 && patch > -0.2 {
                if patch > 0.12 { M::GRASS } else { M::GROUND }
            } else {
                M::ROCK
            };
            (top, M::ROCK)
        }
        Biome::Arctic => {
            let top = if cliff {
                M::ROCK
            } else if shore {
                M::ICE
            } else if (scree && patch > 0.15) || place.hollow < -0.55 {
                M::GRAVEL
            } else {
                M::SNOW
            };
            (top, M::ICE)
        }
        Biome::Dunes => (if cliff { M::SANDSTONE } else { M::SAND }, M::SAND),
        Biome::Canyons => {
            let top = if scree {
                M::SANDSTONE
            } else if stream || place.sediment > 0.5 {
                M::SAND
            } else if patch > 0.22 {
                M::GROUND
            } else {
                M::SANDSTONE
            };
            (top, M::SANDSTONE)
        }
        Biome::Marsh => {
            let top = if cliff {
                M::GROUND
            } else if patch > 0.15 || underwater || place.hollow > 0.3 {
                M::MUD
            } else if patch < -0.25 {
                M::MOSS
            } else {
                M::GRASS
            };
            (top, M::MUD)
        }
        Biome::Lavascape => (
            if !cliff && patch > 0.32 {
                M::LAVA
            } else {
                M::BASALT
            },
            M::BASALT,
        ),
        Biome::Water => (if patch > 0.25 { M::MUD } else { M::SAND }, M::SAND),
    };
    let sandy = !matches!(biome, Biome::Marsh | Biome::Arctic | Biome::Lavascape);
    let top = if shore && !cliff && sandy {
        if underwater && patch > 0.35 {
            M::MUD
        } else {
            M::SAND
        }
    } else {
        top
    };
    (top, if cliff { top } else { under })
}
