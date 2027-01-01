use std::collections::HashMap;

use asterune_runtime::baked_lighting::ScenarioWeights;
use asterune_runtime::world::LightingScenarioState;

#[derive(Default)]
pub struct ScenarioFader {
    shown: HashMap<String, f32>,
}

impl ScenarioFader {
    pub fn advance(&mut self, scenarios: &[LightingScenarioState], dt: f32) -> ScenarioWeights {
        let mut wanted: HashMap<&str, (f32, f32)> = HashMap::new();
        for scenario in scenarios {
            let entry = wanted
                .entry(scenario.name.as_str())
                .or_insert((scenario.target, scenario.fade_time));
            entry.0 = entry.0.max(scenario.target);
            entry.1 = entry.1.max(scenario.fade_time);
        }
        self.shown
            .retain(|name, _| wanted.contains_key(name.as_str()));
        for (name, (target, fade)) in wanted {
            let Some(shown) = self.shown.get_mut(name) else {
                self.shown.insert(name.to_owned(), target);
                continue;
            };
            *shown = approach(*shown, target, fade, dt);
        }
        ScenarioWeights::new(
            self.shown
                .iter()
                .map(|(name, weight)| (name.clone(), *weight)),
        )
    }
}

fn approach(shown: f32, target: f32, fade: f32, dt: f32) -> f32 {
    if fade <= 0.0 || !dt.is_finite() {
        return target;
    }
    let rate = (target - shown).abs().max(1.0) / fade;
    let step = rate * dt.max(0.0);
    if (target - shown).abs() <= step {
        target
    } else {
        shown + step.copysign(target - shown)
    }
}

pub(crate) fn bake_weights(
    scenarios: &[LightingScenarioState],
    on: Option<&str>,
) -> ScenarioWeights {
    ScenarioWeights::new(scenarios.iter().map(|scenario| {
        let weight = if Some(scenario.name.as_str()) == on {
            1.0
        } else {
            0.0
        };
        (scenario.name.clone(), weight)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scenario(name: &str, target: f32, fade_time: f32) -> LightingScenarioState {
        LightingScenarioState {
            id: 1,
            name: name.to_owned(),
            target,
            fade_time,
        }
    }

    #[test]
    fn scenarios_start_settled_then_fade_over_time() {
        let mut fader = ScenarioFader::default();
        let weights = fader.advance(&[scenario("Night", 1.0, 2.0)], 0.5);
        assert_eq!(
            weights.get("Night"),
            1.0,
            "a new scenario starts where it is going"
        );
        let weights = fader.advance(&[scenario("Night", 0.0, 2.0)], 0.5);
        assert!((weights.get("Night") - 0.75).abs() < 1e-6);
        for _ in 0..3 {
            fader.advance(&[scenario("Night", 0.0, 2.0)], 0.5);
        }
        assert_eq!(
            fader
                .advance(&[scenario("Night", 0.0, 2.0)], 0.5)
                .get("Night"),
            0.0
        );
        let instant = fader.advance(&[scenario("Night", 1.0, 0.0)], 0.0);
        assert_eq!(instant.get("Night"), 1.0, "no fade time switches at once");
        assert!(
            fader.advance(&[], 0.1).is_empty(),
            "a removed scenario is forgotten"
        );
    }

    #[test]
    fn bake_pass_enables_only_target_scenario() {
        let scenarios = [scenario("Night", 0.4, 1.0), scenario("Alarm", 1.0, 1.0)];
        let base = bake_weights(&scenarios, None);
        assert_eq!((base.get("Night"), base.get("Alarm")), (0.0, 0.0));
        let night = bake_weights(&scenarios, Some("Night"));
        assert_eq!((night.get("Night"), night.get("Alarm")), (1.0, 0.0));
    }
}
