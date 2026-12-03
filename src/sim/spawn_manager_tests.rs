//! Unit tests for the `Spawns=` pool (GSI-05.08 gap 1).
//!
//! Coverage is scoped to the mechanism this slice landed: pool construction,
//! the update-timer gate (negative half only), the `Spawner=yes` fire
//! hand-off, the missile launch path (stationary gate, kamikaze window, flight
//! speed), the impact damage, both `Kill_All_Spawns` entry points, and the
//! aircraft dock (`ComingHome` → `Reloading` → `ReadyDocked`).
//!
//! The manager's own bodies are compared step by step with the original in
//! `spawn_manager::oracle_tests`; these tests reach them through production.

#![cfg(test)]

use std::collections::BTreeMap;

use crate::map::resolved_terrain::ResolvedTerrainCell;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::spawn_manager::{MissionType, SpawnManagerMode, SpawnSlotState, spawn_manager_ai};
use crate::sim::timer::CdTimer;
use crate::sim::world::Simulation;
use crate::sim::world::map_cell_in_bounds;
use crate::util::fixed_math::SimFixed;

/// A V3 Launcher (missile pool of 1), a Dreadnought (missile pool of 2), an
/// Aircraft Carrier (aircraft pool of 3), and stationary/mobile targets.
///
/// Values mirror the stock `rulesmd.ini` sections named in the survey:
/// `[V3]` L7740, `[DRED]` L8125, `[CARRIER]` L7255.
fn make_spawner_rules() -> RuleSet {
    make_spawner_rules_with_hornet_strength(75)
}

fn make_spawner_rules_with_hornet_strength(strength: i32) -> RuleSet {
    let text = spawner_rules_text().replace(
        "[HORNET]\nName=Hornet\nStrength=75",
        &format!("[HORNET]\nName=Hornet\nStrength={strength}"),
    );
    RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(&text))
        .expect("spawner rules should parse")
}

fn spawner_rules_text() -> &'static str {
    "\
[General]
BuildSpeed=0.75
MultipleFactory=0.7
LowPowerPenaltyModifier=1.25
MinLowPowerProductionSpeed=0.4
MaxLowPowerProductionSpeed=0.85
V3RocketPauseFrames=0
V3RocketTiltFrames=60
V3RocketPitchInitial=0.21
V3RocketPitchFinal=0.5
V3RocketTurnRate=0.05
V3RocketRaiseRate=1
V3RocketAcceleration=0.4
V3RocketAltitude=768
V3RocketDamage=200
V3RocketEliteDamage=400
V3RocketBodyLength=256
V3RocketLazyCurve=yes
V3RocketType=V3ROCKET
DMislPauseFrames=20
DMislTiltFrames=60
DMislPitchInitial=0
DMislPitchFinal=0.5
DMislTurnRate=0.08
DMislRaiseRate=1
DMislAcceleration=0.8
DMislAltitude=768
DMislDamage=300
DMislEliteDamage=600
DMislBodyLength=128
DMislLazyCurve=no
DMislType=DMISL
CMislType=CMISL

[CombatDamage]
V3Warhead=V3WH
V3EliteWarhead=V3EWH
DMislWarhead=DMISLWH
DMislEliteWarhead=DMISLEWH
CMislWarhead=CMISLWH
CMislEliteWarhead=CMISLEWH

[InfantryTypes]

[VehicleTypes]
0=V3
1=DRED
2=CARRIER
3=MOBILE

[AircraftTypes]
0=V3ROCKET
1=DMISL
2=HORNET

[BuildingTypes]
0=TARGET
1=FRAGILE

[Warheads]
0=Special
1=V3WH
2=V3EWH
3=DMISLWH
4=DMISLEWH
5=CMISLWH
6=CMISLEWH

[V3]
Name=V3 Launcher
Cost=800
Strength=150
Armor=light
Speed=4
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}
Sight=20
Primary=V3Launcher
Spawns=V3ROCKET
SpawnsNumber=1
SpawnRegenRate=400
SpawnReloadRate=0
NoSpawnAlt=yes

[DRED]
Name=Dreadnought
Cost=2000
Strength=800
Armor=heavy
Speed=5
Sight=20
Primary=DredLauncher
Spawns=DMISL
SpawnsNumber=2
SpawnRegenRate=80
SpawnReloadRate=0

[CARRIER]
Name=Aircraft Carrier
Cost=2000
Strength=800
Armor=heavy
Speed=5
Sight=20
Primary=HornetLauncher
Spawns=HORNET
SpawnsNumber=3
SpawnRegenRate=600
SpawnReloadRate=150

[MOBILE]
Name=Mobile Target
Strength=500
Armor=heavy
Speed=5

[V3ROCKET]
Name=V3 Rocket
Strength=50
Armor=special_2
Speed=15
Locomotor={B7B49766-E576-11d3-9BD9-00104B972FE8}
MovementZone=Fly
Spawned=yes
MissileSpawn=yes
Ammo=1

[DMISL]
Name=Dread Missile
Strength=50
Armor=special_2
Speed=18
Locomotor={B7B49766-E576-11d3-9BD9-00104B972FE8}
MovementZone=Fly
Spawned=yes
MissileSpawn=yes
Ammo=1

[HORNET]
Name=Hornet
Strength=75
Armor=light
Speed=12
Locomotor={4A582746-9839-11d1-B709-00A024DDAFD1}
MovementZone=Fly
Spawned=yes
Primary=HornetBomb
Ammo=1

[TARGET]
Name=Target
Strength=1000
Armor=heavy
Foundation=1x1

[FRAGILE]
Name=Fragile Target
Strength=50
Armor=heavy
Foundation=1x1

[V3Launcher]
Damage=1
ROF=150
Range=18
MinimumRange=5
Spawner=yes
Projectile=InvisibleHigh
Speed=10
Warhead=Special

[DredLauncher]
Damage=50
ROF=50
Range=25
Spawner=yes
Projectile=InvisibleHigh
Speed=15
Warhead=Special

[HornetLauncher]
Damage=1
ROF=150
Range=25
Spawner=yes
Projectile=Invisible
Speed=10
Warhead=Special

[HornetBomb]
Damage=60
ROF=50
Range=4
Projectile=Invisible
Speed=20
Warhead=Special

[Special]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%

[V3WH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
CellSpread=1.5

[V3EWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
CellSpread=1.5

[DMISLWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
CellSpread=1.5

[DMISLEWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
CellSpread=1.5

[CMISLWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%

[CMISLEWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
"
}

fn flat_terrain_cell(rx: u16, ry: u16) -> ResolvedTerrainCell {
    ResolvedTerrainCell {
        speed_costs: crate::map::resolved_terrain::TEST_OPEN_SPEED_COSTS,
        base_speed_costs: crate::map::resolved_terrain::TEST_OPEN_SPEED_COSTS,
        ..crate::map::resolved_terrain::test_tiberium_cell(rx, ry)
    }
}

fn flat_sim() -> Simulation {
    const WIDTH: u16 = 40;
    const HEIGHT: u16 = 32;
    let mut sim = Simulation::new();
    sim.set_playfield_bounds_for_test(Some(crate::map::playfield::PlayfieldBounds {
        base: 0,
        off_fc: -40,
        off_100: -1,
        off_104: 80,
        off_108: 41,
    }));
    *sim.map.resolved_terrain = Some(crate::map::resolved_terrain::test_grid(
        WIDTH,
        HEIGHT,
        flat_terrain_cell,
    ));
    sim.set_playfield_size_height_for_test(Some(HEIGHT.into()));
    crate::sim::arena_fixture::supply_native_map(&mut sim);
    sim
}

/// [`flat_sim`] with a map `Size=` whose `In_Bounds` diamond (`0x00568300`)
/// holds the V3 tests' cells, as a missile's flight steps require.
fn missile_sim() -> Simulation {
    let mut sim = flat_sim();
    sim.playfield_bounds_mut_for_test().as_mut().unwrap().base = 15;
    sim.set_playfield_size_height_for_test(Some(15));
    sim
}

fn move_target_to_x_distance(sim: &mut Simulation, target_id: u64, distance_leptons: i32) {
    const OWNER_WORLD_X: i32 = 10 * 256 + 128;
    let world_x = OWNER_WORLD_X + distance_leptons;
    let target = sim
        .substrate
        .entities
        .get_mut(target_id)
        .expect("target remains live before manager update");
    target
        .position
        .set_rx_for_test(world_x.div_euclid(256) as u16);
    target.position.set_ry_for_test(10);
    target
        .position
        .set_sub_x_for_test(SimFixed::from_num(world_x.rem_euclid(256)));
    target.position.set_sub_y_for_test(SimFixed::from_num(128));
}

#[test]
fn hornet_launcher_maximum_matches_native_distance_ties() {
    let rules = make_spawner_rules();
    // SpawnManager6B7B43 -> Unit+3AC/6F7780 -> CanFireAt6F77B0 ->
    // InRange6F7220. Its approximate distance accepts 6401 at Range6400;
    // the three original numeric controls bound this shared caller check.
    let native: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
        "tools/spatial_oracle/fv_cell_attack/range_ties.json",
    ))
    .unwrap();
    let rows: Vec<_> = native["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["input"]["range"] == 6400)
        .collect();
    assert_eq!(rows.len(), 3);
    for row in rows {
        let distance = (row["input"]["target_xyz"][0].as_i64().unwrap()
            - row["input"]["source_xyz"][0].as_i64().unwrap()) as i32;
        let accepted = row["result"] == 1;
        let expected_mode = if accepted {
            SpawnManagerMode::Launching
        } else {
            SpawnManagerMode::Idle
        };
        let mut sim = flat_sim();
        let carrier = sim
            .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
            .expect("spawn carrier");
        let target = sim
            .spawn_object("MOBILE", "Yuri", 20, 10, 0, &rules)
            .expect("spawn initially legal mobile target");
        sim.substrate
            .update_spawn_manager(carrier, |manager| {
                manager.set_target(Some(TargetKind::Entity(target)));
                manager.update_timer = CdTimer::default();
            })
            .expect("carrier manager");

        move_target_to_x_distance(&mut sim, target, distance);
        spawn_manager_ai(
            &mut sim,
            &rules,
            carrier,
            &mut crate::sim::world::FrameEffects::default(),
        );

        let manager = sim
            .substrate
            .entities
            .get(carrier)
            .and_then(|entity| entity.spawn_manager())
            .expect("carrier manager after update");
        assert_eq!(manager.mode, expected_mode, "distance {distance}");
        let expected_target = accepted.then_some(TargetKind::Entity(target));
        assert_eq!(
            manager.current_target, expected_target,
            "distance {distance}"
        );
        assert_eq!(manager.queued_target, None, "distance {distance}");
    }
}

/// The launch is the child's Unlimbo (`0x006B7505`) with no `0x00A8E7AC`
/// raised, so Object's class query (`0x005F4F1B`) asks the missile's
/// AircraftClass::Can_Enter_Cell (`0x004196B0`) at its launch Cell. In game
/// mode 0 the current house's aircraft is refused a Cell its house has not
/// mapped; the mission-only latch that would admit it (`+0x3D4`) is set only
/// by a placed Unlimbo, so a first launch is asked. The original ignores the
/// answer: a refused missile stays in limbo where it was, and later passes
/// leave it there.
#[test]
fn a_launch_asks_the_missiles_aircraft_entry_query() {
    use crate::sim::movement::ground_pose::position_world_coord;
    let rules = make_spawner_rules();
    // The Russians have mapped the Cells `mapped` names. Returns whether the
    // missile is in limbo, whether it kept its old Location, and its Cell.
    let launch = |mapped: &dyn Fn((u16, u16)) -> bool| {
        let mut sim = flat_sim();
        sim.session.set_game_mode(
            crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(false),
        );
        let v3 = sim
            .spawn_object("V3", "Russians", 10, 10, 0, &rules)
            .expect("spawn V3");
        let target = sim
            .spawn_object("TARGET", "Yuri", 20, 20, 0, &rules)
            .expect("spawn TARGET");
        let child_id = sim
            .substrate
            .entities
            .get(v3)
            .and_then(|e| e.spawn_manager())
            .and_then(|m| m.slots[0].spawn)
            .expect("child");
        // The fog takes its size after the spawns. The Russians' plane is
        // replaced by one that has mapped exactly the named Cells.
        sim.fog.set_width_for_test(40);
        sim.fog.set_height_for_test(32);
        let owner = sim.interner.get("Russians").unwrap();
        let mut view = crate::sim::vision::OwnerVisibility::new(40, 32);
        for (x, y) in (0..32u16).flat_map(|y| (0..40u16).map(move |x| (x, y))) {
            if mapped((x, y)) {
                view.mark_visible(x, y);
            }
        }
        sim.fog.by_owner_mut_for_test().insert(owner, view);
        let child = sim.substrate.entities.get_mut(child_id).unwrap();
        child
            .seldom
            .discovery
            .set_owned_by_current_house_for_test(true);
        assert!(!child.is_mission_only());
        let before = position_world_coord(&child.position);
        sim.substrate.update_spawn_manager(v3, |manager| {
            manager.set_target(Some(TargetKind::Entity(target)));
        });
        // Idle -> Launching, the slot's launch, then two passes with the
        // missile where the launch left it.
        for _ in 0..4 {
            sim.substrate.update_spawn_manager(v3, |manager| {
                manager.update_timer = CdTimer::default();
            });
            spawn_manager_ai(
                &mut sim,
                &rules,
                v3,
                &mut crate::sim::world::FrameEffects::default(),
            );
        }
        let child = sim.substrate.entities.get(child_id).expect("child alive");
        (
            child.lifecycle.in_limbo(),
            position_world_coord(&child.position) == before,
            (child.position.rx(), child.position.ry()),
        )
    };
    // Mapped everywhere, the missile leaves at its launch Cell.
    let (in_limbo, kept, launch_cell) = launch(&|_| true);
    assert_eq!(
        (in_limbo, kept),
        (false, false),
        "admitted: out at its launch point"
    );
    // The query reads that Cell: mapped alone, it admits the missile there...
    assert_eq!(
        launch(&|cell| cell == launch_cell),
        (false, false, launch_cell)
    );
    // ...and unmapped alone, it refuses it.
    let (in_limbo, kept, _) = launch(&|cell| cell != launch_cell);
    assert_eq!(
        (in_limbo, kept),
        (true, true),
        "refused: in limbo where it was"
    );
}

/// A pass restarts the update timer, so the entity cache copy after it runs
/// every 10 frames; it writes into the cached slot buffer.
#[test]
fn an_ai_pass_copies_into_the_cached_slot_buffer() {
    let rules = make_spawner_rules();
    let mut sim = Simulation::new();
    let v3 = sim
        .spawn_object("V3", "Soviet", 10, 10, 0, &rules)
        .expect("spawn V3");
    sim.substrate
        .update_spawn_manager(v3, |manager| manager.update_timer = CdTimer::default());
    let cached_slots = |sim: &Simulation| {
        sim.substrate
            .entities
            .get(v3)
            .and_then(|entity| entity.spawn_manager())
            .expect("the derived cache remains installed")
            .slots
            .as_ptr()
    };
    let before = cached_slots(&sim);

    spawn_manager_ai(
        &mut sim,
        &rules,
        v3,
        &mut crate::sim::world::FrameEffects::default(),
    );

    let manager = sim.substrate.spawn_manager(v3).expect("manager");
    assert_ne!(manager.update_timer, CdTimer::default(), "the pass ran");
    assert_eq!(
        sim.substrate
            .entities
            .get(v3)
            .and_then(|entity| entity.spawn_manager()),
        Some(manager)
    );
    assert_eq!(
        cached_slots(&sim),
        before,
        "the copy reuses the slot buffer"
    );
}

#[test]
fn spawn_manager_state_contributes_to_the_state_hash() {
    // The hash folds the pool only when present, so prove the presence and the
    // slot machine both move the hash — otherwise slot/timer divergence would
    // go uncaught in lockstep.
    let rules = make_spawner_rules();

    let mut a = Simulation::new();
    let v3_a = a
        .spawn_object("V3", "Soviet", 10, 10, 0, &rules)
        .expect("spawn V3");
    let mut b = Simulation::new();
    let v3_b = b
        .spawn_object("V3", "Soviet", 10, 10, 0, &rules)
        .expect("spawn V3");
    assert_eq!(
        a.state_hash(),
        b.state_hash(),
        "identical worlds must hash identically"
    );

    b.substrate.update_spawn_manager(v3_b, |manager| {
        manager.slots[0].state = SpawnSlotState::InFlight;
    });
    assert_ne!(
        a.state_hash(),
        b.state_hash(),
        "a slot-state divergence must show up in the state hash"
    );

    a.substrate.remove_spawn_manager(v3_a);
    b.substrate.remove_spawn_manager(v3_b);
    assert_eq!(
        a.state_hash(),
        b.state_hash(),
        "removing the pool from both sides converges again"
    );
}

/// The climb accelerates CurrentSpeed up to the type's `Speed=` in leptons a
/// frame (`0x0066291F..0x00662954`): V3ROCKET Speed=15 caps at 15*256/100.
#[test]
fn missile_flight_speed_uses_the_ra2_conversion() {
    let rules = make_spawner_rules();
    let mut sim = flat_sim();
    let v3 = sim
        .spawn_object("V3", "Russians", 10, 10, 0, &rules)
        .expect("spawn V3");
    let target = sim
        .spawn_object("TARGET", "Yuri", 20, 20, 0, &rules)
        .expect("spawn TARGET");
    let child_id = sim
        .substrate
        .entities
        .get(v3)
        .and_then(|e| e.spawn_manager())
        .and_then(|m| m.slots[0].spawn)
        .expect("child");

    for _ in 0..2 {
        sim.substrate.update_spawn_manager(v3, |manager| {
            manager.set_target(Some(TargetKind::Entity(target)));
            manager.update_timer = CdTimer::default();
        });
        spawn_manager_ai(
            &mut sim,
            &rules,
            v3,
            &mut crate::sim::world::FrameEffects::default(),
        );
    }

    let speed = |sim: &Simulation| {
        sim.substrate
            .entities
            .get(child_id)
            .and_then(|c| c.locomotor.as_ref())
            .and_then(|locomotor| locomotor.rocket_runtime())
            .map(|rocket| rocket.current_speed_for_test())
            .expect("rocket")
    };
    let mut fastest: f64 = 0.0;
    for _ in 0..240 {
        let session = &mut *sim.session;
        session.set_binary_frame_for_test(session.binary_frame() + 1);
        sim.process_rocket(
            child_id,
            &rules,
            &mut crate::sim::world::FrameEffects::default(),
        );
        fastest = fastest.max(speed(&sim));
    }
    assert_eq!(
        fastest,
        f64::from(crate::util::fixed_math::ra2_speed_to_leptons_per_frame(15))
    );
    assert_eq!(fastest, 38.0);
}

#[test]
fn reload_due_restores_actual_and_estimated_health_from_child_type() {
    for strength in [75, 100_000, -7, 0, i32::MAX, i32::MIN] {
        let rules = make_spawner_rules_with_hornet_strength(strength);
        let mut sim = flat_sim();
        let carrier = sim
            .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
            .expect("spawn carrier and docked wing");
        let child = sim
            .substrate
            .update_spawn_manager(carrier, |manager| {
                let child = manager.slots[0].spawn.unwrap();
                manager.slots[0].state = SpawnSlotState::Reloading;
                manager.slots[0].timer = CdTimer::default();
                manager.update_timer = CdTimer::default();
                child
            })
            .unwrap();
        let aircraft = sim.substrate.entities.get_mut(child).unwrap();
        aircraft.health.set_for_test(1);
        aircraft.estimated_health = crate::sim::estimated_health::EstimatedHealth::from_raw(-123);
        let strength = rules.object("HORNET").unwrap().strength;

        spawn_manager_ai(
            &mut sim,
            &rules,
            carrier,
            &mut crate::sim::world::FrameEffects::default(),
        );

        let aircraft = sim.substrate.entities.get(child).unwrap();
        assert_eq!(aircraft.health.current(), strength);
        assert_eq!(aircraft.estimated_health.get(), strength);
        let manager = sim
            .substrate
            .entities
            .get(carrier)
            .unwrap()
            .spawn_manager()
            .unwrap();
        assert_eq!(manager.slots[0].state, SpawnSlotState::ReadyDocked);
    }
}

/// Every Hornet's `HornetBomb` frames from a 600-frame Carrier sortie
/// through `advance_tick`, and the wing.
struct StrafingSortie {
    sim: Simulation,
    wing: Vec<u64>,
    bombs: BTreeMap<u64, Vec<u32>>,
}

/// The sortie with strafing Hornets: `HornetBomb` fires a `NormalBomb` (ROT 1,
/// not Inviso), ROF 3. `hornet_keys` extends the fixture's HORNET section. The
/// wing's target is handed to the manager as the Carrier's spawner shot does
/// (`SpawnManagerClass::SetTarget`).
fn strafing_carrier_sortie(hornet_keys: &str) -> StrafingSortie {
    let text = spawner_rules_text()
        .replace(
            "[HORNET]
Name=Hornet
",
            &format!(
                "[HORNET]
Name=Hornet
{hornet_keys}"
            ),
        )
        .replace(
            "[HornetBomb]
Damage=60
ROF=50
Range=4
Projectile=Invisible",
            "[HornetBomb]
Damage=60
ROF=3
Range=5
Projectile=NormalBomb",
        )
        .replace(
            "[Special]",
            "[NormalBomb]
ROT=1
AG=yes

[Special]",
        )
        .replace(
            "[General]
",
            "[General]
CurleyShuffle=yes
",
        );
    let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(&text))
        .expect("strafing carrier rules");
    let mut sim = Simulation::new();
    // The sortie needs a real Size diamond as well as its LocalSize. The
    // shared flat fixture's Size width0 admits no cell at native568300 once
    // a height is supplied; mission-only cruising Hornets can then leave.
    sim.session.set_map_width_for_test(65);
    sim.session.set_map_height_for_test(65);
    sim.install_resolved_terrain_for_new_map(crate::map::resolved_terrain::test_flat_ground_grid(
        65,
    ));
    sim.install_playfield_from_map_header(&crate::map::map_file::MapHeader {
        theater: "TEMPERATE".into(),
        fill: "Clear".into(),
        level: 0,
        width: 32,
        height: 32,
        local_left: 2,
        local_top: 2,
        local_width: 28,
        local_height: 24,
    });
    assert!(sim.rebuild_dynamic_navigation(&rules));
    for cell in [(20, 20), (34, 20)] {
        assert!(
            map_cell_in_bounds(sim.playfield_bounds(), sim.playfield_size_height(), cell),
            "sortie start {cell:?}"
        );
        assert!(crate::sim::cell_rect::cell_is_in_playfield_height_aware(
            (i32::from(cell.0), i32::from(cell.1)),
            sim.playfield_bounds(),
            sim.map.resolved_terrain.as_ref(),
        ));
    }
    let carrier = sim
        .spawn_object("CARRIER", "Americans", 20, 20, 0, &rules)
        .expect("spawn CARRIER");
    let target = sim
        .spawn_object("TARGET", "Yuri", 34, 20, 0, &rules)
        .expect("spawn TARGET");
    let wing: Vec<u64> = sim
        .substrate
        .entities
        .get(carrier)
        .and_then(|e| e.spawn_manager())
        .map(|m| m.slots.iter().filter_map(|s| s.spawn).collect())
        .expect("manager");
    assert_eq!(wing.len(), 3);
    let hornet_bomb = sim.interner.intern("HornetBomb");
    let mut bombs: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
    for _ in 0..600 {
        sim.substrate.update_spawn_manager(carrier, |manager| {
            manager.set_target(Some(TargetKind::Entity(target)));
        });
        sim.fire_events.clear_for_test();
        sim.advance_tick(&[], Some(&rules), None, None, 67);
        let frame = sim.session.binary_frame();
        for event in sim
            .fire_events
            .iter()
            .filter(|e| e.weapon_id == hornet_bomb)
        {
            bombs.entry(event.attacker_id).or_default().push(frame);
        }
    }
    StrafingSortie { sim, wing, bombs }
}

/// Every Hornet of a Carrier wing flies a whole strafe pass: five bombs a
/// weapon ROF apart (Mission_Attack states 4 and 6..9), then its one ammo is
/// paid. The first Hornets up hold over the deck until the whole wing is
/// launched. The fixture Hornet (no `Landable=`) cruises over its hold, and as
/// an armed strafer `0x004D0180` never lets it slow: it circles the hold at
/// full speed. VERA's legacy Fly instead stalled it short of the hold with a
/// zero target speed that no later destination raised again, so only the
/// Hornet launched on the send-out pass ever reached the target. A
/// retail-shaped Hornet (`Landable=`, ROT 3) does not cruise over its hold and
/// slows by distance for it. Either way Fly Process's target speed (`0x004CE145`,
/// `air_movement::write_fly_target_speed`) takes the Hornet to full speed for
/// its run. Before the manager queued Attack in the child's mission owner,
/// `AircraftClass::AI` paid a pass's ammo the frame after its first bomb
/// (`0x0041505E`).
#[test]
#[ignore = "slow; run when changing what it covers"]
fn every_hornet_of_a_carrier_wing_flies_a_whole_strafe_pass() {
    for (shape, hornet_keys) in [("cruising", ""), ("Landable", "Landable=yes\nROT=3\n")] {
        let sortie = strafing_carrier_sortie(hornet_keys);
        for hornet in &sortie.wing {
            let frames = sortie.bombs.get(hornet).map_or(&[][..], Vec::as_slice);
            assert_eq!(
                frames.len(),
                5,
                "{shape} Hornet {hornet}: one pass, five bombs: {:?}",
                sortie.bombs
            );
            for pair in frames.windows(2) {
                assert!(pair[1] - pair[0] >= 3, "a weapon ROF apart: {frames:?}");
            }
            assert_eq!(
                sortie
                    .sim
                    .substrate
                    .entities
                    .get(*hornet)
                    .and_then(|h| h.ammo())
                    .map(|a| a.current()),
                Some(0),
                "{shape} Hornet {hornet}: the pass paid its one ammo"
            );
        }
    }
}

/// One retail launch, read when the slot's AI pass returned: the child's
/// Location, exact Z and GetHeight, and the owner's Location, body heading,
/// its rounded direction (the one the child's Unlimbo takes) and burst index.
struct RetailLaunch {
    missile: crate::sim::components::DriveCoord,
    missile_exact_z: Option<i32>,
    missile_height: i32,
    owner: crate::sim::components::DriveCoord,
    owner_facing: u16,
    owner_dir: u8,
    owner_burst: i32,
}

/// A retail `owner_type` on flat level-4 ground, its body at DirType 0x20 and
/// its burst index at 1 (a burst in progress), launches every slot at a cell,
/// one manager pass per slot. This is the pose the original's case-0 rows
/// were run on (tools/projectile_oracle/ifv_fire_coord.json `spawn_launch`).
fn retail_launches(
    rules: &RuleSet,
    owner_type: &str,
) -> (Simulation, u64, Vec<(u64, RetailLaunch)>) {
    use crate::sim::movement::ground_pose::position_world_coord;

    let mut sim = Simulation::new();
    let house = sim.interner.intern("Russians");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            house, 0, None, true, 0, 10,
        ));
    crate::sim::arena_fixture::flat_arena(&mut sim, rules);
    let terrain = sim.map.resolved_terrain.as_mut().unwrap();
    for y in 0..32 {
        for x in 0..32 {
            terrain.cell_mut_for_test(x, y).unwrap().level = 4;
        }
    }
    // MarkSucceeded seats a ship on this dry fixture ground.
    let owner = sim
        .construct_object_limbo_at_height(
            owner_type,
            "Russians",
            10,
            10,
            0x20,
            4,
            rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .expect("construct owner");
    assert!(
        sim.reveal_constructed_object_at_height(
            owner,
            10,
            10,
            0x20,
            4,
            crate::sim::world::PlacementEvidence::MarkSucceeded,
            rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .is_some()
    );
    {
        let entity = sim.substrate.entities.get_mut(owner).unwrap();
        entity.seldom.weapon_burst.complete_shot(2);
        assert_eq!(entity.seldom.weapon_burst.index(), 1);
    }
    let slots = sim
        .substrate
        .update_spawn_manager(owner, |manager| {
            manager.current_target = Some(TargetKind::Cell(20, 10));
            manager.mode = SpawnManagerMode::Launching;
            manager.slots.len()
        })
        .expect("missile pool");

    let mut launches = Vec::new();
    for slot in 0..slots {
        sim.substrate
            .update_spawn_manager(owner, |manager| {
                manager.update_timer = CdTimer::default();
                manager.spawn_timer = CdTimer::default();
            })
            .unwrap();
        spawn_manager_ai(
            &mut sim,
            rules,
            owner,
            &mut crate::sim::world::FrameEffects::default(),
        );
        let frame = sim.session.binary_frame();
        let owner_entity = sim.substrate.entities.get(owner).unwrap();
        let child = owner_entity.spawn_manager().unwrap().slots[slot]
            .spawn
            .expect("the slot keeps its missile");
        let missile = sim.substrate.entities.get(child).unwrap();
        assert!(!missile.lifecycle.in_limbo(), "slot {slot} launched");
        launches.push((
            child,
            RetailLaunch {
                missile: position_world_coord(&missile.position),
                missile_exact_z: missile.position.exact_z_leptons(),
                missile_height: crate::sim::movement::air_movement::current_fly_height(
                    missile,
                    sim.map.resolved_terrain.as_ref(),
                ),
                owner: position_world_coord(&owner_entity.position),
                owner_facing: owner_entity.body_facing.current(frame),
                owner_dir: owner_entity.body_facing_dir(frame),
                owner_burst: owner_entity.seldom.weapon_burst.index(),
            },
        ));
    }
    (sim, owner, launches)
}

/// `SpawnManagerClass::AI` case 0 (`0x006B73C4..0x006B7585`) against the
/// original's runs (tools/projectile_oracle/ifv_fire_coord.json
/// `spawn_launch.launches`), through the production readers on retail
/// RULESMD/ARTMD: each missile unlimbos at the coordinate and direction the
/// original hands its Unlimbo, Reveal keeps that coordinate as its Location
/// and exact Z, and the owner's burst index ends as the original's. The rows
/// cover V3 (weapon 0, Burst=1, odd owner index), both DRED slots (Burst=2
/// parity) and both BSUB slots (weapon 1, `SecondSpawnOffset=` on the odd
/// slot, `CMislType=`).
#[test]
fn retail_missiles_keep_their_launch_coordinate_from_unlimbo() {
    use crate::rules::flh::Flh;
    use crate::sim::components::DriveCoord;

    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art() else {
        return;
    };
    let native: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
        "tools/projectile_oracle/ifv_fire_coord.json",
    ))
    .unwrap();
    let native = &native["spawn_launch"];
    let int = |value: &serde_json::Value| value.as_i64().unwrap() as i32;
    let coord = |value: &serde_json::Value| DriveCoord {
        x: int(&value[0]),
        y: int(&value[1]),
        z: int(&value[2]),
    };
    let flh =
        |value: &serde_json::Value| Flh::from([int(&value[0]), int(&value[1]), int(&value[2])]);
    // The production readers agree with the original's reads of the inputs.
    for (name, row) in native["types"].as_object().unwrap() {
        let art = rules.art().get(name).unwrap();
        assert_eq!(
            rules.object(name).unwrap().weapon_flh(0, false),
            flh(&row["weapon_flh"][0]),
            "{name}"
        );
        assert_eq!(
            rules.object(name).unwrap().weapon_flh(1, false),
            flh(&row["weapon_flh"][1]),
            "{name}"
        );
        assert_eq!(
            art.second_spawn_offset,
            flh(&row["second_spawn_offset"]),
            "{name}"
        );
    }
    for (name, row) in native["weapons"].as_object().unwrap() {
        let weapon = rules.weapon(name).unwrap();
        assert_eq!(weapon.burst, int(&row["burst"]), "{name}");
        assert_eq!(weapon.spawner, row["spawner"].as_bool().unwrap(), "{name}");
    }
    assert_eq!(rules.missile_spawn.cmisl.type_name, "CMISL");
    let origin = coord(&native["supplied"]["origin"]);
    let heading = native["supplied"]["primary_and_secondary_heading"]
        .as_u64()
        .unwrap() as u16;

    for owner_type in ["V3", "DRED", "BSUB"] {
        let (sim, _, launches) = retail_launches(&rules, owner_type);
        let rows: Vec<_> = native["launches"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["owner"] == owner_type)
            .collect();
        assert_eq!(launches.len(), rows.len(), "{owner_type}");
        for ((_, launch), row) in launches.iter().zip(&rows) {
            assert_eq!(int(&row["burst_before"]), 1, "the fixture's burst index");
            assert_eq!((launch.owner, launch.owner_facing), (origin, heading));
            let expected = coord(&row["unlimbo_coordinate"]);
            assert_eq!(launch.missile, expected, "{row}");
            assert_eq!(launch.missile_exact_z, Some(expected.z), "{row}");
            assert_eq!(
                launch.missile_height,
                expected.z - origin.z,
                "{row}: the owner stands on the floor"
            );
            // The rocket's flight turns the child afterwards; the direction
            // its Unlimbo took is the owner's, rounded.
            assert_eq!(i32::from(launch.owner_dir), int(&row["unlimbo_direction"]));
            assert_eq!(launch.owner_burst, int(&row["burst_after"]), "{row}");
        }
        for (missile, _) in &launches {
            let rocket = sim
                .substrate
                .entities
                .get(*missile)
                .and_then(|m| m.locomotor.as_ref())
                .and_then(|locomotor| locomotor.rocket_runtime())
                .expect("the missile flies on its Rocket locomotor");
            assert!(rocket.is_moving(), "{owner_type}: Move_To took the target");
        }
    }
}

/// Ares 3.0 TechnoClass_PointerGotInvalid_SpawnCloakOwner (1004A910, hook
/// 0x707B19): a live V3's own Detach_All no longer reaches its manager, so
/// the docked missile stays.
#[test]
fn ares_own_detach_all_keeps_the_docked_missile() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = make_spawner_rules();
    let mut sim = missile_sim();
    let v3 = sim
        .spawn_object("V3", "Russians", 10, 10, 0, &rules)
        .expect("spawn V3");
    let docked = |sim: &Simulation| {
        sim.substrate
            .entities
            .get(v3)
            .and_then(|e| e.spawn_manager().cloned())
            .unwrap()
            .slots[0]
            .spawn
    };
    let missile = docked(&sim).expect("a docked missile");
    sim.detach_all_pointer_expired(v3, &rules, &mut crate::sim::world::FrameEffects::default());
    assert_eq!(docked(&sim), Some(missile));
    assert!(
        sim.substrate
            .entities
            .get(missile)
            .unwrap()
            .lifecycle
            .object_alive()
    );
}

/// Phobos `InitialSpawnsNumber=` (`Ext/TechnoType/Body.cpp:1117`,
/// `Ext/Techno/Hooks.Misc.cpp:162-178`): only the first N nodes start live;
/// the tail waits `SpawnRegenRate` before regenerating; unset uses
/// `SpawnsNumber`.
#[test]
fn initial_spawns_number_leaves_the_tail_dead_until_regen() {
    let initial = |keys: &str| {
        let rules = spawner_rules_with_carrier_keys(keys);
        let mut interner = crate::sim::intern::test_interner();
        let obj = rules.object("CARRIER").expect("carrier");
        crate::sim::spawn_manager::init_spawn_manager(obj, &rules, &mut interner, 100)
            .expect("spawn pool")
    };
    let manager = initial("InitialSpawnsNumber=2");
    assert_eq!(manager.slots().len(), 3);
    assert!(manager.slots()[0].timer.expired(100));
    assert!(manager.slots()[1].timer.expired(100));
    assert!(
        !manager.slots()[2].timer.expired(100),
        "the dead tail waits for its regeneration timer"
    );
    assert!(!manager.slots()[2].timer.expired(699));
    assert!(manager.slots()[2].timer.expired(700), "SpawnRegenRate=600");

    let manager = initial("");
    assert!(
        manager.slots().iter().all(|slot| slot.timer.expired(100)),
        "an unset key starts every SpawnsNumber node live"
    );
}

/// Rules with extra `Spawner.*` keys on `[CARRIER]`.
fn spawner_rules_with_carrier_keys(keys: &str) -> RuleSet {
    let text = spawner_rules_text().replace("[CARRIER]", &format!("[CARRIER]\n{keys}\n"));
    RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(&text))
        .expect("spawner phobos rules should parse")
}

/// Run the manager once with its update gate forced open.
fn phobos_tick(sim: &mut Simulation, rules: &RuleSet, carrier: u64) {
    if let Some(manager) = sim
        .substrate
        .entities
        .get_mut(carrier)
        .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
    {
        manager.update_timer = CdTimer::default();
    }
    spawn_manager_ai(
        sim,
        rules,
        carrier,
        &mut crate::sim::world::FrameEffects::default(),
    );
}

/// Phobos `Spawner.DelayFrames` replaces both native launch spacings and the
/// launching AI gate with `min(delay, 10)` (`0x6B73A8/0x6B73B9`, `0x6B7265`).
#[test]
fn spawner_delay_frames_spaces_launches_and_the_ai_gate() {
    for (delay, spacing, gate) in [(3, 3, 3), (25, 25, 10)] {
        let rules = spawner_rules_with_carrier_keys(&format!("Spawner.DelayFrames={delay}"));
        let mut sim = flat_sim();
        sim.session.set_binary_frame_for_test(100);
        let carrier = sim
            .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
            .expect("spawn CARRIER");
        let target = sim
            .spawn_object("TARGET", "Yuri", 20, 10, 0, &rules)
            .expect("spawn TARGET");
        if let Some(manager) = sim
            .substrate
            .entities
            .get_mut(carrier)
            .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
        {
            manager.set_target(Some(TargetKind::Entity(target)));
        }
        // Frame 100 promotes the target into Launching.
        phobos_tick(&mut sim, &rules, carrier);
        sim.session.set_binary_frame_for_test(110);
        phobos_tick(&mut sim, &rules, carrier);
        let manager = sim
            .substrate
            .entities
            .get(carrier)
            .and_then(|e| e.spawn_manager().as_ref())
            .expect("carrier manager");
        assert_eq!(manager.mode, SpawnManagerMode::Launching);
        assert_eq!(
            manager.spawn_timer().duration(),
            spacing,
            "the hook replaces the native spacing (delay {delay})"
        );
        assert_eq!(
            manager.update_timer().duration(),
            gate,
            "the launching gate is min(delay, 10) (delay {delay})"
        );
    }
}

/// Phobos `Spawner.AttackImmediately` sends a freshly launched aircraft at
/// the manager's target with an immediately commenced attack mission instead
/// of the north-hold Move (`0x6B7600`).
#[test]
fn spawner_attack_immediately_launches_the_child_at_the_target() {
    let launch = |keys: &str| {
        let rules = spawner_rules_with_carrier_keys(keys);
        let mut sim = flat_sim();
        sim.session.set_binary_frame_for_test(100);
        let carrier = sim
            .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
            .unwrap();
        let target = sim
            .spawn_object("TARGET", "Yuri", 20, 10, 0, &rules)
            .unwrap();
        if let Some(manager) = sim
            .substrate
            .entities
            .get_mut(carrier)
            .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
        {
            manager.set_target(Some(TargetKind::Entity(target)));
        }
        phobos_tick(&mut sim, &rules, carrier);
        sim.session.set_binary_frame_for_test(110);
        phobos_tick(&mut sim, &rules, carrier);
        let child = sim
            .substrate
            .entities
            .get(carrier)
            .and_then(|e| e.spawn_manager().as_ref())
            .and_then(|m| {
                m.slots
                    .iter()
                    .find(|slot| slot.state == SpawnSlotState::InFlight)
                    .and_then(|slot| slot.spawn)
            })
            .expect("a Hornet is off the deck");
        let child = sim.substrate.entities.get(child).unwrap();
        (child.attack_target.target(), child.mission.current())
    };

    let (attack_target, mission) = launch("Spawner.AttackImmediately=yes");
    assert!(attack_target.is_some(), "the child holds the target");
    assert_eq!(
        mission,
        crate::sim::mission::MissionId::from_known(MissionType::Attack),
        "the attack mission commences at once"
    );

    let (attack_target, mission) = launch("");
    assert!(
        attack_target.is_none(),
        "without the key the child only holds position"
    );
    assert_ne!(
        mission,
        crate::sim::mission::MissionId::from_known(MissionType::Attack)
    );
}

/// Phobos `Spawner.RecycleRange` (`Leptons`, cells x 256) replaces the legacy
/// same-cell dock test, and `Spawner.RecycleAnim` plays once at the dock point.
#[test]
fn spawner_recycle_range_and_anim_control_the_dock() {
    let text = spawner_rules_text().replace(
        "[CARRIER]",
        "[CARRIER]\nSpawner.RecycleRange=0.5\nSpawner.RecycleAnim=RECYANIM\n",
    );
    let text = text.replace(
        "[BuildingTypes]",
        "[Animations]\n0=RECYANIM\n\n[BuildingTypes]",
    );
    let mut rules =
        RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(&text)).expect("rules");
    rules.install_art_data(crate::rules::art_data::ArtRegistry::empty());

    for (offset, docks) in [(512, false), (100, true)] {
        let mut sim = flat_sim();
        sim.session.set_binary_frame_for_test(100);
        let carrier = sim
            .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
            .unwrap();
        let target = sim
            .spawn_object("TARGET", "Yuri", 20, 10, 0, &rules)
            .unwrap();
        for _ in 0..2 {
            if let Some(manager) = sim
                .substrate
                .entities
                .get_mut(carrier)
                .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
            {
                manager.set_target(Some(TargetKind::Entity(target)));
            }
            phobos_tick(&mut sim, &rules, carrier);
        }
        let (slot, hornet) = sim
            .substrate
            .entities
            .get(carrier)
            .and_then(|e| e.spawn_manager().as_ref())
            .and_then(|m| {
                m.slots
                    .iter()
                    .position(|s| s.state == SpawnSlotState::InFlight)
                    .map(|index| (index, m.slots[index].spawn.expect("launched child")))
            })
            .expect("a Hornet is off the deck");
        let carrier_position = sim.substrate.entities.get(carrier).unwrap().position;
        {
            let manager = sim
                .substrate
                .entities
                .get_mut(carrier)
                .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
                .unwrap();
            manager.set_target(None);
            manager.current_target = None;
            manager.slots[slot].state = SpawnSlotState::ComingHome;
        }
        {
            let child = sim.substrate.entities.get_mut(hornet).unwrap();
            child.position = carrier_position;
            let [cx, cy] = crate::sim::movement::ground_pose::position_world_xy(&carrier_position);
            child.position.put_world_xy([cx.wrapping_add(offset), cy]);
        }
        let before = sim.substrate.anims.iter().count();
        phobos_tick(&mut sim, &rules, carrier);
        let manager = sim
            .substrate
            .entities
            .get(carrier)
            .and_then(|e| e.spawn_manager().as_ref())
            .unwrap();
        let docked = manager.slots[slot].state == SpawnSlotState::Reloading;
        assert_eq!(docked, docks, "offset {offset} leptons");
        assert_eq!(
            sim.substrate.anims.iter().count() == before + 1,
            docks,
            "the recycle anim plays only on a dock"
        );
        if docks {
            let position = sim.substrate.entities.get(hornet).unwrap().position;
            assert_eq!(
                (
                    position.rx(),
                    position.ry(),
                    position.sub_x(),
                    position.sub_y(),
                    position.z()
                ),
                (
                    carrier_position.rx(),
                    carrier_position.ry(),
                    carrier_position.sub_x(),
                    carrier_position.sub_y(),
                    carrier_position.z()
                ),
                "SetLocation(carrier) precedes the limbo"
            );
        }
    }
}

/// Phobos `Spawner.LimitRange` drops a live target farther than the strongest
/// `Spawner=yes` weapon range (`ApplySpawnLimitRange`, `0x6F9E50` early block).
#[test]
fn spawner_limit_range_drops_a_target_beyond_the_weapon_range() {
    for (keys, target_cell, height, dropped) in [
        ("Spawner.LimitRange=yes", 34u16, 0, false),
        ("Spawner.LimitRange=yes", 36, 0, true),
        // `DistanceFrom` is planar: a tall target at 24 cells stays inside the
        // 25-cell range even though its 3D distance is larger.
        ("Spawner.LimitRange=yes", 34, 3000, false),
        ("", 36, 0, false),
    ] {
        let rules = spawner_rules_with_carrier_keys(keys);
        let mut sim = flat_sim();
        let carrier = sim
            .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
            .unwrap();
        let target = sim
            .spawn_object("MOBILE", "Yuri", target_cell, 10, 0, &rules)
            .unwrap();
        if height != 0 {
            sim.substrate
                .entities
                .get_mut(target)
                .unwrap()
                .position
                .set_exact_z_leptons_for_test(Some(height));
        }
        let manager = sim
            .substrate
            .entities
            .get_mut(carrier)
            .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
            .unwrap();
        manager.current_target = Some(TargetKind::Entity(target));
        manager.queued_target = None;

        sim.apply_spawn_limit_range(
            carrier,
            &rules,
            None,
            &mut crate::sim::world::FrameEffects::default(),
        );

        let manager = sim
            .substrate
            .entities
            .get(carrier)
            .and_then(|e| e.spawn_manager().as_ref())
            .unwrap();
        assert_eq!(
            manager.current_target.is_none(),
            dropped,
            "keys {keys:?} at cell {target_cell} height {height}"
        );
    }
}

/// Phobos `SpawnManagerClass_AI_PromoteSpawns @ 0x6B7282`: on the manager's
/// AI pass, a per-type `Promote.IncludeSpawns` (falling back to the
/// `[General]` global) lifts every slot child below the owner's Veterancy to
/// the owner's value.
#[test]
fn promote_include_spawns_lifts_children_to_the_owner_rank() {
    for (carrier_keys, general_keys, lifted) in [
        ("Promote.IncludeSpawns=yes\n", "", true),
        ("", "Promote.IncludeSpawns=yes\n", true),
        (
            "Promote.IncludeSpawns=no\n",
            "Promote.IncludeSpawns=yes\n",
            false,
        ),
        ("", "", false),
    ] {
        let text = spawner_rules_text()
            .replace("[General]\n", &format!("[General]\n{general_keys}"))
            .replace(
                "[CARRIER]\nName=",
                &format!("[CARRIER]\n{carrier_keys}Name="),
            );
        let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(&text))
            .expect("spawner rules");
        let mut sim = flat_sim();
        let carrier = sim
            .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
            .unwrap();
        let children: Vec<u64> = sim
            .substrate
            .entities
            .get(carrier)
            .and_then(|e| e.spawn_manager().as_ref())
            .expect("a Spawns= pool")
            .slots
            .iter()
            .filter_map(|slot| slot.spawn)
            .collect();
        assert_eq!(children.len(), 3, "SpawnsNumber=3");
        sim.substrate
            .entities
            .get_mut(carrier)
            .unwrap()
            .veterancy
            .set_elite();
        phobos_tick(&mut sim, &rules, carrier);
        let owner_raw = sim.substrate.entities.get(carrier).unwrap().veterancy.raw();
        for id in children {
            let child = sim.substrate.entities.get(id).unwrap();
            let rank = child.veterancy.rank_kind();
            assert_eq!(
                rank == crate::sim::combat::veterancy::VeterancyRank::Elite,
                lifted,
                "carrier {carrier_keys:?} general {general_keys:?}"
            );
            if lifted {
                assert_eq!(
                    child.veterancy.raw().bits(),
                    owner_raw.bits(),
                    "Add(owner - child) stores the owner's value"
                );
            } else {
                assert_eq!(rank, crate::sim::combat::veterancy::VeterancyRank::Rookie);
            }
        }
    }
}

/// Phobos `SpawnManagerClass_Init_Spawns @ 0x6B6D44`
/// (`Ext/Techno/Hooks.Misc.cpp:162-185`): slot `i` is built as
/// `Spawns_Queue[i]` while the queue has that index; later slots keep the
/// pool's `Spawns=` type.
#[test]
fn spawns_queue_seeds_the_constructor_slots_in_order() {
    let rules = spawner_rules_with_carrier_keys("Spawns.Queue=V3ROCKET,DMISL");
    let mut sim = flat_sim();
    let carrier = sim
        .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
        .expect("spawn CARRIER");

    assert_eq!(
        spawn_slot_type_names(&sim, carrier),
        ["V3ROCKET", "DMISL", "HORNET"]
    );
}

/// Phobos `SpawnManagerClass_Update_Spawns @ 0x6B78D3`
/// (`Ext/Techno/Hooks.Misc.cpp:187-214`): a regenerating slot takes the first
/// queued type that no live node currently carries; once every queued type is
/// alive it falls back to the pool's `Spawns=` type.
#[test]
fn spawns_queue_regeneration_skips_types_that_are_still_alive() {
    let rules = spawner_rules_with_carrier_keys("Spawns.Queue=V3ROCKET,V3ROCKET");
    let mut sim = flat_sim();
    let carrier = sim
        .spawn_object("CARRIER", "Americans", 10, 10, 0, &rules)
        .expect("spawn CARRIER");
    assert_eq!(
        spawn_slot_type_names(&sim, carrier),
        ["V3ROCKET", "V3ROCKET", "HORNET"]
    );

    // Slot 0 lost its child while slot 1 still carries V3ROCKET: both queue
    // entries are alive, so the regeneration uses the pool type.
    let manager = sim
        .substrate
        .entities
        .get_mut(carrier)
        .and_then(|entity| entity.spawn_manager_mut_for_test().as_mut())
        .expect("carrier manager");
    manager.slots[0].spawn = None;
    manager.slots[0].state = SpawnSlotState::Regenerating;
    manager.slots[0].timer = CdTimer::default();
    phobos_tick(&mut sim, &rules, carrier);
    assert_eq!(
        spawn_slot_type_names(&sim, carrier),
        ["HORNET", "V3ROCKET", "HORNET"]
    );

    // With no V3ROCKET left, the next regeneration takes the queue again.
    let manager = sim
        .substrate
        .entities
        .get_mut(carrier)
        .and_then(|entity| entity.spawn_manager_mut_for_test().as_mut())
        .expect("carrier manager");
    manager.slots[1].spawn = None;
    manager.slots[1].state = SpawnSlotState::Regenerating;
    manager.slots[1].timer = CdTimer::default();
    phobos_tick(&mut sim, &rules, carrier);
    assert_eq!(
        spawn_slot_type_names(&sim, carrier),
        ["HORNET", "V3ROCKET", "HORNET"]
    );
}

fn spawn_slot_type_names(sim: &Simulation, owner: u64) -> Vec<String> {
    let manager = sim
        .substrate
        .entities
        .get(owner)
        .and_then(|entity| entity.spawn_manager().as_ref())
        .expect("spawn manager");
    manager
        .slots
        .iter()
        .map(|slot| {
            let child = slot.spawn.expect("every slot is filled");
            sim.interner
                .resolve(sim.substrate.entities.get(child).expect("child").type_ref())
                .to_string()
        })
        .collect()
}

/// `[CombatDamage] MissileSpawnAttackCell=` (`Ext/Rules/Body.cpp:449`, its
/// constructed value true): `SpawnManagerClass_AI_SetDestinationForMissiles
/// @ 0x006B75AC` (`Misc/Hooks.BugFixes.cpp:840-870`) answers a missile's
/// destination with the target's centre Cell, except for a Building target,
/// whose object stays the destination to keep its footprint accurate.
#[test]
fn missile_spawn_attack_cell_sends_the_missile_to_the_target_cell() {
    use crate::sim::components::NavTargetRef;

    let launch_destination = |attack_cell: bool, target_type: &str| {
        let mut rules = make_spawner_rules();
        rules.phobos_globals.missile_spawn_attack_cell = attack_cell;
        let mut sim = flat_sim();
        let v3 = sim
            .spawn_object("V3", "Russians", 10, 10, 0, &rules)
            .expect("spawn V3");
        let target = sim
            .spawn_object(target_type, "Yuri", 20, 20, 0, &rules)
            .expect("spawn the target");
        let child = sim
            .substrate
            .entities
            .get(v3)
            .and_then(|e| e.spawn_manager().as_ref())
            .and_then(|m| m.slots[0].spawn)
            .expect("child");
        if let Some(manager) = sim
            .substrate
            .entities
            .get_mut(v3)
            .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
        {
            manager.set_target(Some(TargetKind::Entity(target)));
        }
        for _ in 0..3 {
            if let Some(manager) = sim
                .substrate
                .entities
                .get_mut(v3)
                .and_then(|e| e.spawn_manager_mut_for_test().as_mut())
            {
                manager.update_timer = CdTimer::default();
            }
            spawn_manager_ai(
                &mut sim,
                &rules,
                v3,
                &mut crate::sim::world::FrameEffects::default(),
            );
            if !sim
                .substrate
                .entities
                .get(child)
                .is_some_and(|child| child.lifecycle.in_limbo())
            {
                break;
            }
        }
        let child = sim.substrate.entities.get(child).expect("child alive");
        assert!(!child.lifecycle.in_limbo(), "the launch happened");
        let destination = child.navigation.nav_com();
        let target_cell = (
            sim.substrate
                .entities
                .get(target)
                .expect("target alive")
                .position
                .rx(),
            sim.substrate
                .entities
                .get(target)
                .expect("target alive")
                .position
                .ry(),
        );
        (destination, NavTargetRef::object(target), target_cell)
    };

    let (destination, object, cell) = launch_destination(true, "MOBILE");
    assert_eq!(
        destination,
        Some(NavTargetRef::cell(cell.0, cell.1)),
        "a Unit target is reduced to its Cell"
    );
    let (destination, object, cell) = launch_destination(false, "MOBILE");
    assert_eq!(destination, Some(object), "the key off keeps the object");
    let (destination, object, _) = launch_destination(true, "TARGET");
    assert_eq!(
        destination,
        Some(object),
        "a Building target keeps the object"
    );
}
