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
    /// The levels that earlier releases of this app pinned. A home one of them wrote stays
    /// openable by an Electron release when a later pin refuses it.
    const EARLIER_PINS: [u32; 2] = [119, 121];

    #[test]
    fn a_home_an_earlier_release_wrote_names_an_electron_release() {
        for level in EARLIER_PINS {
            assert!(
                super::electron_release_for(level).is_some(),
                "no Electron release opens migration {level}"
            );
        }
    }
}
