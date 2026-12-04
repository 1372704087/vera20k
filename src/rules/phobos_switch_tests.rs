//! Functional keys that still used stock readers: each one alone must turn
//! the per-game Phobos switch on (`rules::phobos_switch`).
//!
//! These are the P1 named examples from `docs/phobos-switch-audit.md`.
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;

fn rules(text: &str) -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(text)).expect("Phobos switch fixture parses")
}

#[test]
fn feature_keys_alone_turn_phobos_on() {
    for (key, text) in [
        (
            "Crit.ApplyChancePerTarget",
            "[CombatDamage]\nCrit.ApplyChancePerTarget=yes\n",
        ),
        (
            "Crit.AnimList",
            "[Warheads]\n0=WH\n[WH]\nCrit.AnimList=CRIT\n",
        ),
        (
            "AttackMove.Aggressive (type)",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nAttackMove.Aggressive=yes\n",
        ),
        (
            "AttackMove.Aggressive (global)",
            "[General]\nAttackMove.Aggressive=yes\n",
        ),
        (
            "NoManualMove",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nNoManualMove=yes\n",
        ),
        (
            "Wake.Sinking",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nWake.Sinking=WAKE1\n",
        ),
        (
            "Wake.Grapple",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nWake.Grapple=WAKE1\n",
        ),
        (
            "MakesWake",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nMakesWake=yes\n",
        ),
        (
            "SinkSpeed (type)",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nSinkSpeed=2\n",
        ),
        ("SinkSpeed (global)", "[General]\nSinkSpeed=2\n"),
        (
            "DestroyAnim.Random (global)",
            "[General]\nDestroyAnim.Random=no\n",
        ),
        (
            "Sinkable.SquidGrab (global)",
            "[General]\nSinkable.SquidGrab=no\n",
        ),
        (
            "WalkLocomotorMakesWake",
            "[AudioVisual]\nWalkLocomotorMakesWake=yes\n",
        ),
        (
            "DriveLocomotorMakesWake",
            "[AudioVisual]\nDriveLocomotorMakesWake=yes\n",
        ),
        (
            "HoverLocomotionClassMakesWake",
            "[AudioVisual]\nHoverLocomotionClassMakesWake=yes\n",
        ),
        (
            "ShipLocomotionClassMakesWake",
            "[AudioVisual]\nShipLocomotionClassMakesWake=yes\n",
        ),
        (
            "Harvester.CanGuardArea",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nHarvester.CanGuardArea=yes\n",
        ),
        (
            "Harvester.CanGuardArea.RequireTarget",
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nHarvester.CanGuardArea.RequireTarget=yes\n",
        ),
    ] {
        assert!(rules(text).phobos(), "{key} turns Phobos on");
    }
}

#[test]
fn stock_rules_leave_phobos_off() {
    let retail_like = rules(
        "[General]\nWake=WAKE1\n[CombatDamage]\n[VehicleTypes]\n0=MTNK\n\
         [MTNK]\nStrength=100\nSpeed=6\nPrimary=GUN\n",
    );
    assert!(!retail_like.phobos(), "no Phobos key leaves Phobos off");
}
