//! The star catalogue the engine ships, read from its file: the stars seen
//! with the naked eye, a few of them where and as bright as astronomers
//! give them.

#![expect(
    clippy::unwrap_used,
    reason = "a catalogue that cannot be read should fail the test"
)]

use std::path::Path;

use coriolis_core::stars::{CatalogueEntry, StarCatalogue, equatorial_direction};

/// Fewest and most stars the naked eye may see in the whole sky, down to
/// magnitude 6.5: about 9,000.
const NAKED_EYE_STARS: std::ops::RangeInclusive<usize> = 8_500..=9_500;
/// Angle within which a known star is looked for, in degrees.
const SEARCH_DEGREES: f32 = 0.1;
/// How far a known star's magnitude may be from the published one.
const MAGNITUDE_TOLERANCE: f32 = 0.1;

fn shipped_catalogue() -> StarCatalogue {
    StarCatalogue::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/samples/sky/stars.ron"),
    )
    .unwrap()
}

/// The star of the catalogue nearest the right ascension and declination
/// given, in degrees, if one lies within the angle searched.
fn star_near(
    catalogue: &StarCatalogue,
    right_ascension: f32,
    declination: f32,
) -> Option<CatalogueEntry> {
    let looked_for = equatorial_direction(right_ascension, declination);
    let cosine = SEARCH_DEGREES.to_radians().cos();
    catalogue
        .stars
        .iter()
        .copied()
        .filter(|entry| equatorial_direction(entry.0, entry.1).dot(looked_for) >= cosine)
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

#[test]
fn the_shipped_catalogue_holds_the_stars_of_the_naked_eye() {
    let catalogue = shipped_catalogue();
    assert!(
        NAKED_EYE_STARS.contains(&catalogue.stars.len()),
        "{}",
        catalogue.stars.len()
    );
    let brightest = catalogue
        .stars
        .iter()
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .unwrap();
    // Sirius, the brightest star of the night.
    assert!(
        (brightest.2 - -1.46).abs() < MAGNITUDE_TOLERANCE,
        "{brightest:?}"
    );
}

#[test]
fn known_stars_are_where_and_as_bright_as_published() {
    let catalogue = shipped_catalogue();
    // Right ascension and declination (J2000) in degrees, visual magnitude.
    for (name, right_ascension, declination, magnitude) in [
        ("Sirius", 101.287, -16.716, -1.46),
        ("Vega", 279.235, 38.784, 0.03),
        ("Polaris", 37.955, 89.264, 1.98),
    ] {
        let star = star_near(&catalogue, right_ascension, declination)
            .unwrap_or_else(|| panic!("{name} is missing"));
        assert!(
            (star.2 - magnitude).abs() < MAGNITUDE_TOLERANCE,
            "{name}: {star:?}"
        );
    }
}
