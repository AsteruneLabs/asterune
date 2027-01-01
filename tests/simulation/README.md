# Physics simulation scenarios

These versioned JSON fixtures create their places exclusively through the
public Astra API. `asterune-game-core` runs them at 240 Hz and captures full
transform, linear/angular velocity, active contacts, sleep state, and the
network owner of every tracked part.

The checked-in tolerances assert broad behavioral differences and guard
against regressions in the simulation. Tighter golden values can replace them
without changing the runner.

## Offline and online

A scene that lists `players` also gets run distributed — a server relaying what
its clients simulate, one client per player, wired the way `game-service` and
the engine are — and has to satisfy exactly the same expectations from every
peer, including one who only watches. That is the contract a place cares about:
it behaves the same online as it does offline. `SimulationScenario::run_distributed`
is the runner; `network-blast` and `network-dominoes` are the fixtures.

Ownership follows the players' positions, so where a scene stands its players
decides which assemblies each client simulates and which it only watches.

## Repeatability

`repeat_tolerance` is how far two runs of a scene may drift. Rapier packs a
contact island's constraints into SIMD lanes, so anything past a single body
reproduces to a few ULPs rather than bit for bit, and toppling debris amplifies
those ULPs. Set it to `null` for a scene whose outcome is genuinely chaotic — a
domino chain exists precisely because a tiny nudge decides the collapse — and
let the expectations, which are validated on both runs, carry the contract.
Widening the budget past the scale that separates a scene's outcomes would only
make it look checked.
