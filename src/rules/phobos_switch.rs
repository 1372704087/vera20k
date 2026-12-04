//! Whether Phobos plays in a game: the one per-game switch the run-time
//! Phobos paths read, through
//! [`RuleSet::phobos`](crate::rules::ruleset::RuleSet::phobos).
//!
//! An engine extension is in every build and switches on from the game's data
//! (AGENTS.md, "Stability, extensions and online play"), as a modder expects
//! from Phobos.dll: adding Phobos keys to an INI is all it takes. Phobos plays
//! in a game when its Rules projection or processing passes find a key that a
//! Phobos reader asked for and no stock, Ares, Kratos or NPatch reader read in
//! that section. The shared `read_phobos_*` readers open that scope, as do
//! inline reads wrapped in [`phobos_read`]; the parallel AI queue limits
//! (`rules::phobos_parallel_ai_queues`), the last-legs sale, hunt and regroup
//! switches (`[General] AIFireSale`, `AIFireSaleDelay`, `AIAllToHunt`,
//! `GatherWhenMCVDeploy`), the AI's spare power (`[AI] EnablePowerSurplus`,
//! `PowerSurplus.ScaleToDrainAmount`) and the target zone scan (a TechnoType's
//! `TargetZoneScanType`) are examples. `AllowParallelAIQueues`, which Ares
//! reads too, turns neither switch on. Retail data holds none of these keys,
//! so a retail game plays as gamemd.
//!
//! A mod can also declare Phobos in its `mod.ini`, as it declares Ares:
//! `[Extensions] Phobos=yes` turns Phobos on for every game it loads, even
//! when its rules carry no Phobos key of their own. The declaration is saved
//! with the processed rules, so a save, a replay and every peer agree. No
//! player setting forces Phobos off; the game's data still decides when the
//! key is `no` or absent.
//!
//! Both the projection's reads and the processing passes' recorded reads
//! count: `PhobosInputs` carries the Phobos-only keys the passes found (their
//! type readers run there) and [`PhobosInputs::decide`] folds them together
//! with the projection's own `KeyReads`.
//!
//! The answer comes from the recorded reads that also decide Ares
//! (`ares_switch::record`), and the RuleSet stores it, so a save, a replay
//! and every peer reach it again from the same rules, mode and map. A game
//! whose data names none of those keys plays as gamemd even though every
//! build carries the Phobos code.

use crate::rules::ares_switch::KeyReads;
use std::collections::BTreeSet;

/// One Phobos read written inline (a struct field), marked as a Phobos
/// reader's, so its key turns Phobos on (see the module notes). The scope is
/// noted by the reader recorder both switches share
/// (`ares_switch::phobos_reads`).
pub(crate) fn phobos_read<T>(read: impl FnOnce() -> T) -> T {
    let _phobos = crate::rules::ares_switch::phobos_reads();
    read()
}

/// The Phobos inputs a processed Rules result carries to its projection: the
/// Phobos-only keys its passes found. The passes own the type readers
/// (`ObjectType::from_section`, the warhead/weapon readers), so their keys
/// never reach the projection's own [`KeyReads`] and must be carried here,
/// as `AresInputs` carries the Ares keys.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PhobosInputs {
    /// `(section, key)` pairs only a Phobos reader of the passes found.
    keys: BTreeSet<(String, String)>,
}

impl PhobosInputs {
    pub(crate) fn from_passes(reads: &KeyReads) -> Self {
        Self {
            keys: reads
                .phobos_only()
                .map(|(section, key)| (section.to_owned(), key.to_owned()))
                .collect(),
        }
    }

    /// The Phobos key that turns Phobos on once the projection's own reads are
    /// in: the first pass key that remains after the projection's stock, Ares,
    /// Kratos and NPatch reads, else the first projection-only key.
    fn deciding_key<'a>(&'a self, projection: &'a KeyReads) -> Option<(&'a str, &'a str)> {
        self.keys
            .iter()
            .map(|(section, key)| (section.as_str(), key.as_str()))
            .filter(|(section, key)| !projection.read_outside_phobos(section, key))
            .chain(projection.phobos_only())
            .min()
    }

    /// Whether Phobos plays in the game whose Rules projection made these
    /// reads: the selected mod declared `[Extensions] Phobos=yes`, or a key
    /// only Phobos readers found in the passes or the projection. What decided
    /// goes to the log, so a modder can see why.
    pub(crate) fn decide(&self, projection: &KeyReads, required: bool) -> bool {
        if required {
            log::info!(
                "Phobos plays in this game: the selected mod declares [Extensions] Phobos=yes"
            );
            return true;
        }
        match self.deciding_key(projection) {
            Some((section, key)) => {
                log::info!("Phobos plays in this game: [{section}] {key} is a Phobos key");
                true
            }
            None => false,
        }
    }
}

#[cfg(all(test, tests_rules_o_z))]
#[path = "phobos_switch_tests.rs"]
mod tests;
