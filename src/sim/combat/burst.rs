//! Retained TechnoClass firing indices, independent of Target and its orders.

use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

use crate::rules::ruleset::RuleSet;
use crate::sim::world::Simulation;

/// Techno+3B8: ctor6F2F01 initializes zero; FireAt6FF274 increments before
/// GetROF and6FF2C5 stores the signed remainder afterwards. Target assignment
/// to another non-null target does not reset it. Assign_Target6FCF5B clears
/// it on a changed assignment to null (the same-target early exit does not).
/// A spawn manager's missile launch whose GetWeapon(0) has `Burst > 1` sets
/// it to the slot's parity around its GetFLH and stores 0 after the child's
/// Unlimbo (`0x006B73F6`, `0x006B7585`).
/// Unit ReceiveGunner/RemoveGunner increment the receiving owner's index
/// before GetROF without applying a remainder (`0x00746493`, `0x0074656C`).
/// This owner replaces the old target-owned remaining-shot count. FLH and
/// the next GetROF branch both read this retained index.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
pub struct WeaponBurst {
    index: i32,
    /// Techno+43C: constructor6F3046 initializes zero. FireAt6FEADA reads
    /// this independent fan position, then6FEBC5..6FEBDC increments/wraps
    /// it. Assign_Target and the ordinary burst's remainder do not reset it.
    #[serde(default)]
    radial_index: i32,
    /// Phobos `TechnoExt::ForceFullRearmDelay` (`Ext/Techno/Body.h:47`,
    /// constructor false at `Body.h:108`): the `Burst.FireWithinSequence`
    /// overrun arm sets it (`Ext/Infantry/Hooks.Firing.cpp:129`) so the current
    /// shot arms the full rearm (`0x6FD054` skips the mid-burst branch) and the
    /// shot's burst step clears it and resets the index (`0x6FF660` logic).
    #[serde(default)]
    force_full_rearm: bool,
    /// Phobos `TechnoExt::LastRearmWasFullDelay` (`Ext/Techno/Body.h:48`,
    /// constructor false at `Body.h:109`, saved at `Body.cpp:1172`): the
    /// arm GetROF answered, written by the same `0x6FD054` hook that reads
    /// `force_full_rearm` — false on entry, true only on the ordinary
    /// full-rearm arm — and by `0x6FD0B5` on that arm. Above `0x6FD054` the
    /// early returns keep it. The charge-turret AttachEffect reader is
    /// [`crate::sim::game_entity::GameEntity::phobos_scale_charge_turret_delay`].
    #[serde(default)]
    last_rearm_was_full_delay: bool,
}

impl Hash for WeaponBurst {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.index.hash(state);
        // Preserve established hashes when the additional retained state is
        // zero; no fan history then distinguishes this object.
        if self.radial_index != 0 {
            b"radial-fire-index".hash(state);
            self.radial_index.hash(state);
        }
        if self.force_full_rearm {
            b"force-full-rearm".hash(state);
        }
        if self.last_rearm_was_full_delay {
            b"last-rearm-was-full-delay".hash(state);
        }
    }
}

impl WeaponBurst {
    pub(crate) fn index(self) -> i32 {
        self.index
    }

    pub(crate) fn next_index(self) -> i32 {
        self.index.wrapping_add(1)
    }

    /// Store the signed INC before GetROF. Gunner handover keeps this value;
    /// a completed FireAt also applies its weapon's remainder below.
    pub(crate) fn advance(&mut self) -> i32 {
        self.index = self.next_index();
        self.index
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn radial_index(self) -> i32 {
        self.radial_index
    }

    /// Consume the positive RadialFireSegments fan at6FEAC5..6FEBE6. This
    /// occurs before pitch/launch can fail, independently of complete_shot.
    /// Preserve signed INC and CMP, including out-of-range loaded counters.
    pub(crate) fn take_radial_index(&mut self, segments: i32) -> i32 {
        let index = self.radial_index;
        if segments > 0 {
            let next = index.wrapping_add(1);
            self.radial_index = if next >= segments { 0 } else { next };
        }
        index
    }

    /// Store 0: Assign_Target's null arm (`0x006FCF5B`) and a missile launch
    /// that set the index to its slot's parity (`SpawnManagerClass::AI`,
    /// `0x006B7585`).
    pub(crate) fn reset(&mut self) {
        self.index = 0;
    }

    /// A plain store of `TechnoClass+3B8`, without the increment: Phobos
    /// `AircraftExt::FireWeapon` writes `CurrentBurstIndex = bombDropCount % 2
    /// == 0` before a single-shot strafing shot
    /// (`Ext/Aircraft/Body.cpp:26-27`).
    pub(crate) fn set_index(&mut self, index: i32) {
        self.index = index;
    }

    pub(crate) fn complete_shot(&mut self, burst: i32) {
        // Native faults on Burst=0. Aircraft never calls FireAt for that
        // value; the ordinary caller retains its existing max(1) policy.
        self.index = self.advance().wrapping_rem(burst);
        // Phobos `TechnoClass_FireAt_LateLogic` (`0x6FF660`,
        // `Ext/Techno/Hooks.Firing.cpp:902-910`): a forced full rearm also
        // restarts the burst, so the next cycle begins at its first shot.
        if self.force_full_rearm {
            self.force_full_rearm = false;
            self.index = 0;
        }
    }

    /// Phobos `TechnoExt::ForceFullRearmDelay`; read by GetROF's `0x6FD054`
    /// full-rearm bypass.
    pub(crate) const fn force_full_rearm(self) -> bool {
        self.force_full_rearm
    }

    /// The `Burst.FireWithinSequence` overrun arm's set.
    pub(crate) fn set_force_full_rearm(&mut self) {
        self.force_full_rearm = true;
    }

    /// Phobos `TechnoExt::LastRearmWasFullDelay`: the arm the last GetROF
    /// answered. Its writer is [`Self::record_rearm_arm`].
    pub(crate) const fn last_rearm_was_full_delay(self) -> bool {
        self.last_rearm_was_full_delay
    }

    /// Store the flag write of the GetROF arm that answered
    /// (`Ext/Techno/Hooks.Firing.cpp:1124`, `:1139`). An arm above `0x6FD054`
    /// writes nothing, so [`RearmArm::Untouched`] keeps the previous value.
    /// The flag itself is Phobos state (`TechnoExt`), so a build without that
    /// feature records nothing.
    pub(crate) fn record_rearm_arm(&mut self, arm: crate::sim::combat::rof::RearmArm) {
        if let Some(full) = arm.last_rearm_was_full_delay() {
            self.last_rearm_was_full_delay = full;
        }
    }
}

/// Phobos `TechnoExt::UpdateRecountBurst` (`Ext/Techno/Body.Update.cpp:544-566`),
/// called from `OnEarlyUpdate` (`:22`): with `RecountBurst` enabled, no
/// target, a retained burst index and the last weapon's
/// `LastFireBulletFrame + max(ROF, 30)` elapsed, the index resets and a
/// positive remaining ROF re-arms the shot. No RNG, attachment or detach is
/// involved.
pub(crate) fn update_phobos_recount_burst(sim: &mut Simulation, id: u64, rules: &RuleSet) {
    let frame = sim.session.binary_frame() as i32;
    let Some(entity) = sim.substrate.entities.get(id) else {
        return;
    };
    let Some(obj) = sim.interner.object_type(entity.type_ref(), rules) else {
        return;
    };
    if !obj
        .phobos_recount_burst
        .unwrap_or(rules.phobos_globals.recount_burst)
    {
        return;
    }
    let index = entity.seldom.weapon_burst.index();
    if index == 0 || entity.attack_target.target().is_some() {
        return;
    }
    let Some(last_ref) = entity.seldom.phobos_last_weapon_type else {
        return;
    };
    let Some(weapon) = rules.weapon(sim.interner.resolve(last_ref)) else {
        return;
    };
    if weapon.burst == 0 {
        return;
    }
    let threshold = weapon.rof.max(30);
    if entity
        .last_fire_frame
        .frame()
        .wrapping_add(i64::from(threshold))
        > i64::from(frame)
    {
        return;
    }
    let ratio = f64::from(index) / f64::from(weapon.burst);
    let rof = (ratio * f64::from(weapon.rof) * entity.phobos_rof_multiplier()) as i32;
    let rof = rof.wrapping_sub(threshold);
    let Some(entity) = sim.substrate.entities.get_mut(id) else {
        return;
    };
    if rof > 0 {
        entity.rearm_after_fire(frame, rof);
    }
    entity.seldom.weapon_burst.reset();
}

/// NPatch bug-fix item 43 (#2949): a Unit's `Burst=1` direct shot consumes a
/// two-slot parity, so the FLH lateral mirror alternates launch sides. Native
/// wrapped the single-slot burst to 0 and the Aegis fired from one side
/// forever. Other classes keep the native remainder — the DESO and SHK are
/// infantry — and a multi-slot burst is unchanged.
pub(crate) fn npatch_burst_slots(
    burst: i32,
    category: crate::map::entities::EntityCategory,
    npatch_fixes: bool,
) -> i32 {
    if npatch_fixes && category == crate::map::entities::EntityCategory::Unit && burst == 1 {
        2
    } else {
        burst.max(1)
    }
}

#[cfg(all(test, tests_sim_combat_a_c))]
mod tests {
    use super::*;
    use crate::sim::combat::TargetKind;
    use crate::sim::game_entity::GameEntity;
    use crate::sim::mission::concrete_effects::represented_assign_target;

    #[test]
    fn radial_index_matches_original_signed_increment_without_changing_burst() {
        let rows: Vec<serde_json::Value> = serde_json::from_str(crate::test_fixture::text(
            "tools/projectile_oracle/radial_launch.json",
        ))
        .unwrap();
        for row in rows {
            let index = row["radial_index"].as_i64().unwrap() as i32;
            let mut state = WeaponBurst {
                index: 7,
                radial_index: index,
                force_full_rearm: false,
                last_rearm_was_full_delay: false,
            };
            assert_eq!(
                state.take_radial_index(row["radial_segments"].as_i64().unwrap() as i32),
                index
            );
            assert_eq!(
                state.radial_index(),
                row["radial_next"].as_i64().unwrap() as i32
            );
            assert_eq!(state.index(), 7);
        }
    }

    #[test]
    fn burst_index_matches_original_signed_increment_and_remainder() {
        let rows: Vec<serde_json::Value> = serde_json::from_str(crate::test_fixture::text(
            "tools/spatial_oracle/techno_burst_index.json",
        ))
        .unwrap();
        assert_eq!(rows.len(), 54);
        for row in rows {
            let mut burst = WeaponBurst {
                index: row["index"].as_i64().unwrap() as i32,
                ..Default::default()
            };
            assert_eq!(
                burst.next_index(),
                row["get_rof_indices"][0].as_i64().unwrap() as i32
            );
            burst.complete_shot(row["burst"].as_i64().unwrap() as i32);
            assert_eq!(
                burst.index(),
                row["next_index"].as_i64().unwrap() as i32,
                "{row}"
            );
        }
    }

    /// NPATCH (NPExt bug-fix changelog item 54, issue #2945): the resumed
    /// burst completes and wraps, so a Burst weapon cannot cycle fresh
    /// bursts through a mid-burst cancellation.
    #[test]
    fn npatch_an_interrupted_burst_resumes_instead_of_reloading_free() {
        use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
        use crate::sim::command::Command;
        use crate::sim::pathfinding::PathGrid;
        use crate::sim::world::Simulation;

        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[Animations]\n0=VEHCHUTE\n\
             [General]\nNPatch=yes\nVehicleParachute=VEHCHUTE\n\
             [VehicleTypes]\n0=TANK\n[TANK]\nStrength=200\nSpeed=6\nPrimary=Gun\n\
             [Gun]\nDamage=10\nROF=100\nRange=8\nBurst=2\n",
        ))
        .unwrap();
        assert!(rules.npatch(), "VehicleParachute turns NPatch on");
        let grid = PathGrid::new(32, 32);
        let mut sim = Simulation::with_seed(0);
        crate::sim::world::install_fixture_path_grid(&mut sim.map.path_grid, Some(&grid));
        let id = sim
            .spawn_object("TANK", "Americans", 4, 4, 64, &rules)
            .unwrap();
        let entity = sim.substrate.entities.get_mut(id).unwrap();
        represented_assign_target(
            entity,
            Some(TargetKind::Cell(5, 4)),
            rules.ares_form(),
            rules.npatch_fixes(),
        );
        entity.seldom.weapon_burst.complete_shot(2);
        assert_eq!(entity.seldom.weapon_burst.index(), 1, "mid-burst");
        assert!(sim.apply_command("Americans", &Command::Stop { entity_id: id }, Some(&rules)));
        assert_eq!(
            sim.substrate
                .entities
                .get(id)
                .unwrap()
                .seldom
                .weapon_burst
                .index(),
            1,
            "the interruption keeps the burst slot"
        );
        // The resumed burst completes: the next shot wraps back to 0.
        let entity = sim.substrate.entities.get_mut(id).unwrap();
        entity.seldom.weapon_burst.complete_shot(2);
        assert_eq!(entity.seldom.weapon_burst.index(), 0, "the burst wrapped");
    }

    #[test]
    fn target_burst_reset_matches_original_setter_and_callers() {
        let rows: Vec<serde_json::Value> = serde_json::from_str(crate::test_fixture::text(
            "tools/spatial_oracle/techno_target_burst.json",
        ))
        .unwrap();
        assert_eq!(rows.len(), 108);
        let target = |value: &serde_json::Value| match value.as_u64().unwrap() {
            0 => None,
            1 => Some(TargetKind::Cell(5, 4)),
            2 => Some(TargetKind::Cell(6, 4)),
            other => panic!("unexpected native target {other}"),
        };
        // The setter takes the game's answer; this bare entity has no Rules,
        // so each native row runs both ways.
        for (row, ares) in rows.iter().flat_map(|row| [(row, false), (row, true)]) {
            let mut entity = GameEntity::test_default(1, "MTNK", "Americans", 4, 4);
            represented_assign_target(&mut entity, target(&row["previous"]), ares, false);
            entity.seldom.weapon_burst.index = row["index"].as_i64().unwrap() as i32;
            entity
                .passive_scan
                .set_passively_acquired_target_for_test(row["passive"].as_u64().unwrap() != 0);
            represented_assign_target(&mut entity, target(&row["requested"]), ares, false);
            // Ares 0x6FCF53 (1005D320) keeps the index on every assignment.
            let next_index = if ares {
                &row["index"]
            } else {
                &row["next_index"]
            };
            assert_eq!(
                entity.seldom.weapon_burst.index(),
                next_index.as_i64().unwrap() as i32,
                "{row} ares={ares}"
            );
            assert_eq!(
                entity.passive_scan.acquired(),
                row["next_passive"].as_u64().unwrap() != 0,
                "{row}"
            );
            assert_eq!(
                entity.attack_target.target(),
                target(&row["target"]),
                "{row}"
            );
        }
    }

    /// Phobos `TechnoExt::UpdateRecountBurst`
    /// (`Ext/Techno/Body.Update.cpp:544-566`): with `RecountBurst` on, a
    /// stale retained index with no target resets and a positive remaining
    /// ROF re-arms the shot.
    #[test]
    fn recount_burst_resets_a_stale_index_and_rearms_the_shot() {
        use crate::rules::ini_parser::IniFile;
        use crate::sim::world::Simulation;
        let rules = |type_keys: &str, global: &str| {
            RuleSet::from_ini(&IniFile::from_str(&format!(
                "[General]\n{global}\
                 [VehicleTypes]\n0=TANK\n[InfantryTypes]\n[AircraftTypes]\n[BuildingTypes]\n\
                 [TANK]\nStrength=300\nPrimary=Gun\n{type_keys}\
                 [Gun]\nDamage=10\nROF=60\nBurst=1\nRange=6\nWarhead=WH\n\
                 [WH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n"
            )))
            .unwrap()
        };
        let recount = |rules: &RuleSet| {
            let mut entity = GameEntity::test_default(1, "TANK", "Americans", 5, 5);
            entity.seldom.weapon_burst.set_index(2);
            entity.last_fire_frame.set_for_test(-100);
            let mut sim = Simulation::new();
            *sim.interner = crate::sim::intern::test_interner();
            entity.seldom.phobos_last_weapon_type = Some(sim.interner.intern("Gun"));
            sim.substrate.entities.insert(entity);
            super::update_phobos_recount_burst(&mut sim, 1, rules);
            let entity = sim.substrate.entities.get(1).unwrap();
            (
                entity.seldom.weapon_burst.index(),
                entity.seldom.rearm_timer.remaining(0),
            )
        };
        // `Burst=1` with a retained index of 2: ratio 2 x ROF 60 - 60 = 60.
        assert_eq!(recount(&rules("RecountBurst=yes\n", "")), (0, 60));
        assert_eq!(recount(&rules("", "")), (2, 0), "default off");
        assert_eq!(
            recount(&rules("", "RecountBurst=yes\n")),
            (0, 60),
            "the global enables it"
        );
        assert_eq!(
            recount(&rules("RecountBurst=no\n", "RecountBurst=yes\n")),
            (2, 0),
            "the type key overrides the global"
        );
    }
}

/// NPatch item 43 (#2949): a Unit's Burst=1 shot uses two parity slots, so
/// the FLH side alternates and the stored index stays 0/1. Infantry (DESO,
/// SHK), other classes, multi-slot bursts and stock keep the native slot.
#[cfg(all(test, tests_sim_combat_a_c))]
mod npatch_burst_tests {
    use super::*;

    #[test]
    fn npatch_a_unit_burst_one_shot_alternates_and_stays_bounded() {
        use crate::map::entities::EntityCategory;
        assert_eq!(npatch_burst_slots(1, EntityCategory::Unit, true), 2);
        let mut state = WeaponBurst::default();
        for expected in [1, 0, 1, 0] {
            state.complete_shot(npatch_burst_slots(1, EntityCategory::Unit, true));
            assert_eq!(state.index(), expected);
        }
        for (burst, category, fixes, expected) in [
            (1, EntityCategory::Infantry, true, 1),
            (1, EntityCategory::Unit, false, 1),
            (2, EntityCategory::Unit, true, 2),
            (1, EntityCategory::Structure, true, 1),
        ] {
            assert_eq!(
                npatch_burst_slots(burst, category, fixes),
                expected,
                "{category:?} burst {burst} fixes {fixes}"
            );
        }
    }
}
