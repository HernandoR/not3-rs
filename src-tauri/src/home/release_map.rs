//! Which Electron Not3 Code release writes a given database migration level, so a refused
//! home can name the release that opens it.

/// The newest Electron release whose migration ledger equals each level's, id for id and
/// name for name.
const ELECTRON_RELEASES: &[(u32, &str)] = &[(119, "v0.1.0"), (121, "v0.1.0-rc.4")];

pub(crate) fn electron_release_for(migration: u32) -> Option<&'static str> {
    ELECTRON_RELEASES
        .iter()
        .find(|(level, _)| *level == migration)
        .map(|(_, release)| *release)
}

#[cfg(test)]
mod tests {
    use super::super::ledger_pin::PINNED_MIGRATION;

    #[test]
    fn the_pinned_level_names_an_electron_release() {
        assert!(super::electron_release_for(PINNED_MIGRATION).is_some());
    }
}
