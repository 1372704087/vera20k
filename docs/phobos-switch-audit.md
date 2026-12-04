# Phobos switch coverage audit (post-merge)

Audit of `rules.phobos()` coverage after merging `upstream/main` into
`phobos-local` (B direction). Commit under audit: `568469eba4` on
`feature/phobos-merge-main`; merge commit `23691b5170`.

The question: for every runtime Phobos path, is there at least one Phobos key
that the Rules projection can see, so that writing that key turns the path on?
A path whose keys are never recorded is dead for a mod that uses only those
keys; it runs only when another feature's key or `[Extensions] Phobos=yes`
turns the game-wide switch on.

> **P1 update (2026-12-04).** The registration layer landed in
> `6b1963ec0c` and `23aeb1dee8`. Every shared `read_phobos_*` reader now opens
> the Phobos scope, `PhobosInputs` carries pass-only keys to the projection,
> and the named stock-reader keys now register: `Deploy.*`,
> `IsSimpleDeployer.*`, `Powered.KillSpawns`, `LaserTrail.Types`,
> `DebrisMinimums`, `DebrisAnims`, `[General] Debris.Conventional`, `Crit.*`,
> `AttackMove.*` and `NoManualMove`. The nine runtime tests from this audit pass,
> and new activation tests cover the deploy and rules families. The counts below
> are the pre-P1 snapshot; the remaining gaps are the families not named here,
> ART-only activation for `LaserTrail.Types`, and the untouched app/save layout
> modules.
>
> **P1b sinking/wake update (2026-12-04, `a2b416d5b8`).** This family now
> registers `SinkSpeed` (type and `[General]`), `Sinkable.SquidGrab` (type and
> `[General]`), `DestroyAnim.Random` (`[General]`), `Wake.Sinking`,
> `Wake.Grapple`, `MakesWake`, and the four `[AudioVisual]
> *LocomotorMakesWake=` globals. The same commit restores five merge-dropped
> consumers: the `Sinkable` death gate, `DestroyAnim.Random`'s facing pick, the
> `Wake.Grapple` type override, the `Sinkable.SquidGrab` cull branch, and the
> `MakesWake` resolver behind `spawn_wakes_for_frame`. Focused tests cover each
> behavior and key-only activation. Residual: no Walk movement wake pass exists,
> so `WalkLocomotorMakesWake=yes` and a type `MakesWake=yes` on a walker remain
> dormant, as recorded in `phobos-makes-wake.md`.
>
> **P1c harvester guard update (2026-12-04).** `PhobosHarvesterGuard::from_section`
> now opens a `phobos_read` scope, so `Harvester.CanGuardArea` and
> `Harvester.CanGuardArea.RequireTarget` alone turn the switch on. The merge had
> also dropped the consumer: `evaluate_foot_area_guard` no longer checked the
> key before its stock `Queue(Harvest, 0)`. The gate is restored with the native
> split (`0x4D6D34`): a human-owned Unit harvester whose type sets the key keeps
> Area Guard, and `RequireTarget` keeps it only when the Area Guard threat scan
> finds a target. `phobos_harvester_guard_tests` covers key-only activation,
> no-threat fallback and the retail positive arm.

## Result

The merge exposed the whole Phobos port but did not widen the switch.

| Measure | Count |
|---|---:|
| `rules.phobos()` occurrences | 156 |
| Runtime gates (production files, excluding tests and comments) | **150** |
| Production files with a runtime gate | **67** |
| Distinct `read_phobos_*` keys | **506** |
| `read_phobos_*` call sites | **535** |
| `phobos_read` scopes | **56** (55 production + 1 test) |
| Production files with a `phobos_read` scope | **11** |
| Distinct literal keys directly inside a scope | **41** (plus the airburst method scope) |
| `phobos*.rs` modules | **165** |
| Phobos feature modules with their own switch scope | **5** |

The five feature modules are `phobos_globals`, `phobos_rate_down`,
`phobos_units`, `phobos_airburst` and `phobos_parallel_ai_queues`. The other
scopes sit in `object_type`, `object_type/reader`, `ruleset/general`,
`superweapon_type`, `native_processing/pass_processor` and
`native_processing/pass_techno`.

`phobos-local` has the same 56 scopes and the same `decide`; the merge did
not drop registrations. The gap predates the merge and became player-visible
when the build gates went away.

The practical effect: a mod that writes `Crit.Chance`, `CrushForwardTiltPerFrame`,
`AttackMove.Aggressive`, `Powered.KillSpawns`, `LaserTrail.Types` or
`IsSimpleDeployer.ConsiderPathfinding` gets stock behavior, because none of
those reads records a Phobos key. It gets Phobos behavior only if it also
writes one of the registered keys (41 literal keys plus the airburst family)
or declares `[Extensions] Phobos=yes`.

## What counts as coverage

`phobos_switch::decide` returns true when either:

1. the selected mod declares `[Extensions] Phobos=yes`, or
2. the projection's `KeyReads` has at least one key recorded under
   `Reader::Phobos` that no stock, Ares, Kratos or NPatch reader also saw.

`Reader::Phobos` is selected by the thread-local depth opened by
`phobos_read`. A key read outside that scope is recorded as stock, even when
the method is named `read_phobos_*`. Therefore a reader's name does not imply
coverage; the scope does.

The current module docs in `src/rules/phobos_switch.rs` describe only the
original always-on pieces (parallel AI queues, AI fire sale/hunt/MCV gather,
AI spare power, target zone scan). That description matches the 41-key
bootstrap set, not the full port.

## Stale "four extensions" contract (fixed)

`docs/phobos.md` used to say:

- "Four of these extensions are in every build" (parallel AI queues, skirmish
  AI dehardcoding, AI spare power, target zone scan), and
- "The rest is not ported yet... Its code is still behind
  `cfg(feature = "phobos")`".

The merge removed those build gates and set `PHOBOS_ENABLED = true`
(`src/rules/mod.rs:222`); only one comment still mentions the old cfg. So the
docs describe the pre-merge build, while the binary now contains all 150
gates. This is the structural reason the switch is under-covered: the port
moved from "only four features compiled" to "everything compiled", but the
registration work stayed at the four-feature stage.

`PHOBOS_ENABLED` itself said "False in every build" in its comment while its
value was `true`; P2 corrected that comment.

## Families that self-activate

These have at least one registered key, so a mod using only that family turns
Phobos on:

| Family | Registered keys | Gate examples |
|---|---|---|
| AI fire sale / hunt / MCV gather | `AIFireSale`, `AIFireSaleDelay`, `AIAllToHunt`, `GatherWhenMCVDeploy` | `house_strategy.rs`, `world_spawn.rs` |
| AI spare power | `EnablePowerSurplus`, `PowerSurplus.ScaleToDrainAmount` | `power_system.rs` |
| Parallel AI queues | `ForbidParallelAIQueues` family | production paths |
| Target zone scan | `TargetZoneScanType` | `greatest_threat.rs` |
| Cloak / parasite | `Cloak.KickOutParasite` | `parasite.rs` |
| Warp away | `WarpAway` | `temporal.rs`, teleport paths |
| Overpower / C4 / reveal | `Overpower.*`, `CanC4.AllowZeroDamage`, `RevealToAll.Radius` | combat paths |
| Paradrop / aircraft edge | `ParadropMission`, `AIParadropMission`, `AircraftSpawnFromEdge`, `AircraftRetreatToEdge` | `aircraft/*` |
| Keep alive | `KeepAlive.*` | lifecycle reveal |
| Unit repair | `Units.RepairRate`, `Units.RepairStep`, `Units.RepairPercent`, `Units.UseRepairCost` | docking/hospital |
| Rate down | `RateDown.*` | firing |
| EMPulse | `EMPulse.WeaponIndex`, `EMPulse.SuspendOthers` | superweapon |
| Deploying anims | `DeployingAnims`, `DeployingAnim.*` | `unit_simple_deploy.rs` (deploy-anim path only) |
| Airburst | `PhobosAirburstType::from_section` scope | airburst detonation |
| Art image swap | `ArtImageSwap` | `animation_sequence.rs` |
| Berzerk on allies | `AllowBerzerkOnAllies` | `receiver_call.rs` |

This is a bootstrap set, not a feature-complete set.

## Families with no self-activating key

Representative, not exhaustive. "No own key" means the family's keys are read
but not recorded; the gate still runs if another family's key or
`[Extensions] Phobos=yes` turns the global switch on.

| Family | Runtime gates | Own key recorded? | Evidence |
|---|---:|---|---|
| Crush / tilt / crush slowdown | 9 in `sim/movement` (`per_cell`, `track_speed`, `track_host`) | No | `CrushForwardTiltPerFrame`, `TiltsWhenCrushes.*`, `CrushOverlayExtraForwardTilt` read at `src/rules/object_type.rs:1051-1062`; gates at `src/sim/movement/per_cell.rs:830-850` |
| Critical hit | combat | No | `Crit.*` read in `src/rules/phobos_crit.rs` around `:296`; gate `src/sim/combat/world_receiver.rs:633` |
| Warhead debris | combat | No | `DebrisMinimums` read with `read_int_list` at `src/rules/object_type.rs:1398` and `src/rules/warhead_type.rs:1080`; `DebrisAnims` at `warhead_type.rs:1066-1072`; gates in `world_receiver` |
| Attack move | 4 in `sim/mission` | No | `AttackMove.*` read in `src/rules/phobos_attack_move.rs:85-96`; gate `src/sim/mission/mega_mission.rs:419` |
| Powered kill | 1 in `sim/spawn_manager.rs` | No | `Powered.KillSpawns` read with `read_bool` at `src/rules/object_type.rs:1030`; gate `src/sim/spawn_manager.rs:887` |
| Laser trail | presentation/sim trail | No | `LaserTrail.Types` read with `read_string_with` at `src/rules/phobos_laser_trail.rs:196` |
| Simple deployer pathfinding | 3 in `sim/unit_simple_deploy` | Yes (`Deploy.*`, `IsSimpleDeployer.*`) | P1, `6b1963ec0c`; `phobos_deploy_gates_tests` covers key-only activation |
| Fly no wobbles | presentation | No | key read at `src/rules/object_type/reader.rs:305` and `ruleset/loading.rs:1642`; gate `src/app/presentation/instances/units.rs:480` |
| Interceptor / bullet interception | 12 in `sim/world/techno_ai*` | No | `phobos_interceptor` has no `phobos_read` |
| Sinking / wake | 2 in `sim/world` | Yes (`SinkSpeed`, `Sinkable.SquidGrab`, `DestroyAnim.Random`, `Wake.*`, `MakesWake`) | P1b, `a2b416d5b8` |
| Harvester skip / guard | 2 in `sim/miner` | Yes (`Harvester.CanGuardArea*`) | `PhobosHarvesterGuard::from_section` has a `phobos_read` scope; P1c |
| Bunker | 1 in `sim/docking/building_dock` | No (the second gate there is unit repair, covered) | bunker keys read in `phobos_*` modules without a scope |
| Capture / mind control | 3 in `sim/capture_manager` | No | `phobos_*` readers without a scope |
| Production placement / voice | 3 in `sim/production` | No | `VoiceCreated` and placement keys read without a scope |
| Superweapon chaining | 1 in `sim/superweapon/chaining` | No | `phobos_sw_chaining` has no scope |
| Radiation | 1 in `sim/radiation` | No | `phobos_radiation` has no scope |
| Presentation overlays / lighting / sidebar / render | 29 in `app/presentation`, plus 3 input and 1 UI | No (except self-heal pips via `Units.*`) | `FlyNoWobbles`, sidebar and overlay keys read without a scope |
| Anim class update/spawn | 6 in `sim/anim_class` | No | `Anim.Update` and spawn keys read without a scope |
| Drop payload | 3 in `sim/aircraft/drop_payload` | No | targeting fix keys read without a scope |

## Three failure modes

### 1. Correct reader, missing scope

`read_phobos_nullable_double("CrushForwardTiltPerFrame", ...)` at
`object_type.rs:1062` is a real Phobos reader, but it is not inside
`phobos_read`. The key is recorded as stock, so `phobos_only()` is empty and
the gate at `per_cell.rs:830` never runs.

This is the dominant mode: 506 distinct Phobos keys exist, but only 41
literal keys are directly inside a scope.

### 2. Phobos key read through a non-Phobos reader

`IsSimpleDeployer.ConsiderPathfinding` is read with `read_ares_bool` at
`phobos_deploy.rs:67`; `Powered.KillSpawns` with `read_bool` at
`object_type.rs:1030`; `LaserTrail.Types` with `read_string_with` at
`phobos_laser_trail.rs:196`. Wrapping every `read_phobos_*` method does not
cover these. They need their own scope or a Phobos reader with the same parse
semantics. `phobos_rate_down.rs:49-60` is the working pattern: each key is
read with `read_ares_int` / `read_ares_bool` inside an explicit `phobos_read`
scope, so the reader name does not matter.

### 3. Read after the gate

If a key is read only inside a `if rules.phobos()` branch, the switch cannot
be turned on by that key. No instance was confirmed in the sampled paths, but
the rule is a constraint on the fix: all activation reads happen during the
Rules projection, before the gate is evaluated. In particular, do not move a
reader into the gated sim path to "fix" coverage.

## Failing tests are the same bug

The nine runtime failures sampled after the merge are consistent with missing
registration, not with lost merge logic:

- `sim::deploy::phobos_deploy_gates_tests::consider_pathfinding_gates_the_simple_deployer_cell`
  writes `IsSimpleDeployer.ConsiderPathfinding` and `DisallowedLandTypes`; the
  second assertion expects the gate open, but the key is read with
  `read_ares_bool` and is not recorded.
- `sim::movement::per_cell::crush_tests` three failures write crush keys that
  are read with `read_phobos_nullable_*` but not scoped.
- `sim::combat::world_receiver::debris_tests` three failures write
  `DebrisMinimums` / `DebrisAnims`; these are plain readers or unscoped
  Phobos readers.
- `sim::spawn_manager::powered_kill_tests::an_offline_building_kills_its_attacking_and_returning_children`
  writes `Powered.KillSpawns`, read with `read_bool`.
- `sim::laser_trail::tests::projectile_trails_use_the_predicted_drawn_coordinate`
  writes `LaserTrail.Types`, read with `read_string_with`.

Do not fix these by adding `[Extensions] Phobos=yes` to the fixtures. That
hides the registration gap and leaves key-only mods broken. Fix the readers,
then re-run the tests unchanged.

## Fix plan

### P0: decide the contract before touching tests

Recommended: keep the contract in `AGENTS.md` — a Phobos key in the game's
data turns Phobos on. That means every implemented feature needs at least one
self-activating key. The alternative, requiring `[Extensions] Phobos=yes` for
everything, is simpler but contradicts the documented key-based behavior and
would make most existing Phobos mods silently stock.

Do not merge #5187 while the "all compiled, few registered" state remains.
The contract-compliant end state is registration, not a new build feature or
a fixture that declares `[Extensions] Phobos=yes` everywhere; the latter would
make the port look complete while key-only mods stay stock.

### P1: register readers centrally

1. Make each `IniSection::read_phobos_*` method open `phobos_read` around its
   lookup. `read_phobos_nullable_with` is the common delegate for many
   variants, but `read_phobos_double_list`, the int-pair/triple readers, the
   color/vector readers and `read_phobos_nullable_allow_none_with` do not all
   go through it; cover each one. This turns the 535 call sites into
   registration points during the projection without 535 manual wrappers. The
   506-key inventory is the review surface: a reader that also serves a stock
   key must stay outside the scope or use explicit per-key marking. Where a
   helper is shared with Ares, scope at the Phobos type's `from_section`
   instead of at the helper.
2. For Phobos-owned keys read through stock/Ares readers, either convert to a
   `read_phobos_*` variant with identical parse semantics or wrap the single
   read in `phobos_read(|| ...)`. Start with the failing examples:
   `IsSimpleDeployer.*`, `Deploy.*`, `Powered.KillSpawns`, `NoManualMove`,
   `LaserTrail.Types`, `DebrisMinimums`, `DebrisAnims`, `Crit.*`,
   `AttackMove.*`, `FlyNoWobbles`.
3. Do not wrap a whole `ObjectType::from_section`: it also reads stock keys,
   and marking those as Phobos-only would turn the switch on for retail data.
   Wrap per Phobos field or per Phobos type reader.
4. Preserve the "no stock/Ares reader saw it" filter. A key that Ares also
   reads (`AllowParallelAIQueues`, `MaxDebris` and similar) must not be the
   only activation key for a Phobos feature; pair it with a Phobos-only key.

### P1: tests

- Add table-driven activation tests: one INI snippet per feature family with a
  representative key, assert `rules.phobos()` is true; the same rules without
  the key assert false; retail INI asserts false.
- Re-run the nine failing tests with no fixture changes. They should pass once
  their readers are registered.
- Add a guard test or a `phobos_switch` registry check that every runtime
  `rules.phobos()` gate file has a registered key test. A static inventory is
  acceptable if it is generated and checked in, but it must fail when a new
  `rules.phobos()` site appears without a registration entry.

### P2: docs and cleanup

- Rewrite `docs/phobos.md`: remove "four of these extensions" and the
  "rest is behind cfg(feature = phobos)" paragraph; state which feature
  families are ported and that all of them self-activate from their keys.
- Rewrite the `src/rules/phobos_switch.rs` module docs: they currently list
  only the bootstrap readers, which is no longer the intended coverage.
- Fix the `PHOBOS_ENABLED` comment ("False in every build" while the value is
  `true`) and remove the stale cfg comment at `src/rules/mod.rs:218`.
- Keep this audit's inventory current when new Phobos keys are added; the
  506-key count is a snapshot, not a target.

## Appendix: gate inventory

`docs/phobos-switch-audit-gates.csv` lists all 150 runtime gate sites with
file, line, condition and area. `docs/phobos-switch-audit-modules.csv` lists
all 165 `phobos*.rs` modules with their `read_phobos_*` call count, distinct
key count and whether the module has its own `phobos_read` scope; only five
of the 165 have one. Keep both in sync when gates move or new ones appear.

## Reproduction

From the merge worktree:

```text
rg -c '\.phobos\(\)' src
rg -n 'read_phobos[a-z_]*\(' src/rules
rg -n 'phobos_read\(' src/rules
```

The runtime-gate count excludes `*_tests.rs`, `tests/` and comment lines. The
key count uses distinct quoted keys passed to `read_phobos_*`; method-call
scopes such as `PhobosAirburstType::read_keys` are counted as one scope, not
as their individual keys.
