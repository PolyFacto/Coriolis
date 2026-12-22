//! The light of the scene at a moment of the world: the sun, the moon and
//! the stars placed by astronomy for the place of its map, and how the
//! picture is exposed under them with the lighting values the server
//! imposes. Also what the sky is drawn with: the moon's map and the stars of
//! the catalogue.

use std::path::Path;

use coriolis_core::content::MapSettings;
use coriolis_core::stars::StarCatalogue;
use coriolis_core::texture::{TextureRole, mean_luminance};
use coriolis_import::decode_png;
use coriolis_render::{
    AtmosphereLight, BloomBlur, BloomSettings, CelestialSphere, ExposureSettings, Eye,
    IndirectLightSettings, LightShadowSettings, MAX_BLOOM_BLURS, PROBE_GRID_LIMIT,
    PROBE_RAYS_LIMIT, PROBE_RAYS_PER_FRAME_LIMIT, PROBES_PER_AXIS_LIMIT, Picture, ProbeSources,
    Renderer, ShadowSettings, SkyLights, SkyOcclusionSettings, Star, TemporalAaSettings,
    horizontal_illuminance,
};
use coriolis_sim::astronomy::sky_bodies;
use coriolis_sim::calendar::CalendarDate;
use coriolis_sim::clock::WorldTime;
use coriolis_sim::{
    BloomTuning, ExposureTuning, IndirectLightTuning, LightingTuning, LocalLightTuning,
    MAX_GRID_PROBES_PER_AXIS, MAX_PROBE_GRIDS, MAX_PROBE_RAYS_PER_FRAME, MAX_RAYS_PER_PROBE,
    ShadowTuning, SkyOcclusionTuning, TemporalAaTuning,
};

use crate::app::ClientError;
use crate::scene::encoded_at_high_quality;

/// The moment the sample scenes show until the server tells its clock, and
/// at which replayed flights are drawn so that their reports stay
/// comparable: 21 August 2026 at 13:42, the sun 46 degrees high in the
/// south-west of the district, where the fixed sun of the views before
/// step 9 stood.
pub(crate) const FIXED_AFTERNOON: WorldTime = WorldTime {
    date: CalendarDate {
        year: 2026,
        month: 8,
        day: 21,
    },
    hour: 13.7,
};

/// The colour map of the moon, under the content folder.
const MOON_MAP: &str = "samples/sky/T_Moon_BaseColor.png";

/// The catalogue of the stars, under the content folder.
const STAR_CATALOGUE: &str = "samples/sky/stars.ron";

/// What lights the scene at one moment and how its picture is exposed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SceneLight {
    /// The sun and the moon.
    pub(crate) sky: SkyLights,
    /// The turn of the stars and the phase of the moon.
    pub(crate) celestial: CelestialSphere,
    /// How the light becomes the picture.
    pub(crate) picture: Picture,
    /// How much of the sky each pixel sees is worked out.
    pub(crate) sky_occlusion: SkyOcclusionSettings,
    /// How the probes of indirect light are placed, traced and mixed.
    pub(crate) indirect_light: IndirectLightSettings,
    /// How the sun and the moon cast shadows.
    pub(crate) shadows: ShadowSettings,
    /// How many point and spot lights cast shadows, and how those are read.
    pub(crate) light_shadows: LightShadowSettings,
    /// How each frame is mixed with the ones before it.
    pub(crate) temporal_aa: TemporalAaSettings,
}

impl SceneLight {
    /// The light of a map lying at `place` at `time`, exposed as
    /// `lighting` says, the eye adapting.
    pub(crate) fn at(time: WorldTime, place: &MapSettings, lighting: &LightingTuning) -> Self {
        let bodies = sky_bodies(time.date, time.hour, place);
        let sky = SkyLights {
            sun: AtmosphereLight {
                direction: bodies.direction_to_sun,
                illuminance_lux: bodies.sun_illuminance,
            },
            moon: AtmosphereLight {
                direction: bodies.direction_to_moon,
                illuminance_lux: bodies.moon_illuminance,
            },
        };
        Self {
            sky,
            celestial: CelestialSphere {
                world_from_equatorial: bodies.world_from_equatorial,
                moon_phase_angle: bodies.moon_phase_angle,
            },
            picture: Picture {
                illuminance_lux: horizontal_illuminance(&sky),
                exposure: exposure_settings(&lighting.exposure),
                bloom: bloom_settings(&lighting.bloom),
                eye: Eye::Adapts,
            },
            sky_occlusion: sky_occlusion_settings(&lighting.sky_occlusion),
            indirect_light: indirect_light_settings(&lighting.indirect_light),
            shadows: shadow_settings(&lighting.shadows),
            light_shadows: light_shadow_settings(&lighting.lights),
            temporal_aa: temporal_aa_settings(&lighting.temporal_aa),
        }
    }
}

/// The values of the lighting file for the temporal anti-aliasing as the
/// renderer takes them.
fn temporal_aa_settings(tuning: &TemporalAaTuning) -> TemporalAaSettings {
    TemporalAaSettings {
        current_frame_weight: tuning.current_frame_weight,
        sharpening: tuning.sharpening,
        history_spread: tuning.history_spread,
        still_history_spread: tuning.still_history_spread,
        still_frame_weight: tuning.still_frame_weight,
    }
}

/// The values of the lighting file for the shadows of point and spot
/// lights as the renderer takes them.
fn light_shadow_settings(tuning: &LocalLightTuning) -> LightShadowSettings {
    LightShadowSettings {
        priority_shadows: tuning.priority_shadows,
        nearest_shadows: tuning.nearest_shadows,
        depth_bias: tuning.depth_bias,
        normal_bias: tuning.normal_bias,
        filter_radius: tuning.filter_radius,
    }
}

// Every value of probes the server may impose is within what the renderer
// holds.
const _: () = assert!(MAX_PROBE_GRIDS <= PROBE_GRID_LIMIT);
const _: () = assert!(MAX_GRID_PROBES_PER_AXIS <= PROBES_PER_AXIS_LIMIT);
const _: () = assert!(MAX_RAYS_PER_PROBE <= PROBE_RAYS_LIMIT);
const _: () = assert!(MAX_PROBE_RAYS_PER_FRAME <= PROBE_RAYS_PER_FRAME_LIMIT);

/// The values of the lighting file for the probes of indirect light as the
/// renderer takes them: they follow changes in their reaction time.
fn indirect_light_settings(tuning: &IndirectLightTuning) -> IndirectLightSettings {
    let mut spacings = [0.0; PROBE_GRID_LIMIT];
    for (spacing, value) in spacings.iter_mut().zip(&tuning.spacings) {
        *spacing = *value;
    }
    IndirectLightSettings {
        enabled: tuning.enabled,
        grid_probes: tuning.grid_probes,
        spacings,
        grid_count: tuning.spacings.len().min(PROBE_GRID_LIMIT),
        rays_per_probe: tuning.rays_per_probe,
        rays_per_frame: tuning.rays_per_frame,
        reaction_time: tuning.reaction_time,
        ray_distance: tuning.ray_distance,
        normal_bias: tuning.normal_bias,
        view_bias: tuning.view_bias,
        sources: ProbeSources {
            lamps: tuning.bounces.lamps,
            emissive: tuning.bounces.emissive,
        },
        reflections: tuning.reflections,
        settles: false,
    }
}

/// The sky occlusion values of the lighting file as the renderer takes them.
fn sky_occlusion_settings(tuning: &SkyOcclusionTuning) -> SkyOcclusionSettings {
    SkyOcclusionSettings {
        enabled: tuning.enabled,
        rays_per_pixel: tuning.rays_per_pixel,
        max_distance: tuning.max_distance,
        blur_radius: tuning.blur_radius,
        depth_threshold: tuning.depth_threshold,
        normal_threshold_degrees: tuning.normal_threshold,
        history_frames: tuning.history_frames,
    }
}

/// The shadow values of the lighting file as the renderer takes them.
fn shadow_settings(tuning: &ShadowTuning) -> ShadowSettings {
    ShadowSettings {
        cascade_ends: tuning.cascade_ends,
        far_distance: tuning.far_distance,
        far_interval: tuning.far_interval,
        depth_bias: tuning.depth_bias,
        normal_bias: tuning.normal_bias,
        filter_radius: tuning.filter_radius,
        contact_length: tuning.contact_length,
    }
}

/// The exposure values of the lighting file as the renderer takes them.
fn exposure_settings(tuning: &ExposureTuning) -> ExposureSettings {
    ExposureSettings {
        dusk_ev100: tuning.dusk_ev100,
        night_darkness: tuning.night_darkness,
        night_ev100: tuning.night_ev100,
        light_adaptation_stops: tuning.light_adaptation_stops,
        dark_adaptation_stops: tuning.dark_adaptation_stops,
        speed_up: tuning.speed_up,
        speed_down: tuning.speed_down,
        low_percent: tuning.low_percent,
        high_percent: tuning.high_percent,
        night_low_percent: tuning.night_low_percent,
        night_high_percent: tuning.night_high_percent,
    }
}

/// The bloom values of the lighting file as the renderer takes them: the
/// blurs the file lists, the others weighing nothing.
fn bloom_settings(tuning: &BloomTuning) -> BloomSettings {
    let mut blurs = [BloomBlur {
        size: 0.0,
        weight: 0.0,
    }; MAX_BLOOM_BLURS];
    for (place, blur) in blurs.iter_mut().zip(&tuning.blurs) {
        *place = BloomBlur {
            size: blur.size,
            weight: blur.weight,
        };
    }
    BloomSettings {
        intensity: tuning.intensity,
        size_scale: tuning.size_scale,
        ceiling_stops: tuning.ceiling_stops,
        blurs,
    }
}

/// Gives the renderer the moon's map and the stars of the catalogue found
/// under `content`. A missing or unusable file is reported to the console:
/// the moon is then drawn plain and the sky without stars.
///
/// # Errors
///
/// Fails when the renderer cannot take the map or the stars.
pub(crate) fn upload_sky(renderer: &mut Renderer, content: &Path) -> Result<(), ClientError> {
    let moon_path = content.join(MOON_MAP);
    match std::fs::read(&moon_path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| decode_png(&bytes).map_err(|error| error.to_string()))
    {
        Ok(image) => {
            let mean = mean_luminance(&image);
            let map = encoded_at_high_quality(image, TextureRole::BaseColour)?;
            renderer.set_moon_map(&map, mean)?;
        }
        Err(error) => tracing::warn!(
            "the moon is drawn plain: its map {} is not used: {error}",
            moon_path.display()
        ),
    }
    let catalogue_path = content.join(STAR_CATALOGUE);
    if catalogue_path.exists() {
        match StarCatalogue::load(&catalogue_path) {
            Ok(catalogue) => {
                let stars: Vec<Star> = catalogue
                    .stars()
                    .map(|star| Star {
                        direction: star.direction,
                        illuminance: star.colour * star.illuminance,
                    })
                    .collect();
                tracing::info!(
                    "{} stars drawn from {}",
                    stars.len(),
                    catalogue_path.display()
                );
                renderer.set_stars(&stars)?;
            }
            Err(error) => tracing::warn!(
                "no star is drawn: the catalogue {} is not used: {error}",
                catalogue_path.display()
            ),
        }
    } else {
        tracing::info!(
            "no star is drawn: there is no catalogue at {}",
            catalogue_path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;
    use coriolis_core::math::Vec3;
    use coriolis_render::cascades::ShadowedLight;
    use coriolis_server::BUILT_IN_LIGHTING;

    use super::*;

    fn lighting() -> LightingTuning {
        parse_record(BUILT_IN_LIGHTING).unwrap()
    }

    fn place() -> MapSettings {
        MapSettings {
            latitude: 50.45,
            north: 0.0,
        }
    }

    #[test]
    fn the_fixed_afternoon_is_the_sun_of_step_8() {
        let light = SceneLight::at(FIXED_AFTERNOON, &place(), &lighting());
        let step_8_sun = Vec3::new(-0.45, -0.6, 0.8).normalize();
        let sun = light.sky.sun.direction.normalize();
        assert!(sun.angle_between(step_8_sun).to_degrees() < 1.0, "{sun}");
        assert!(light.picture.illuminance_lux > 50_000.0);
        assert_eq!(light.picture.eye, Eye::Adapts);
    }

    #[test]
    fn night_is_lit_by_the_moon_and_far_darker_than_day() {
        let full_moon_night = WorldTime {
            date: CalendarDate {
                year: 2026,
                month: 12,
                day: 23,
            },
            hour: 23.5,
        };
        let night = SceneLight::at(full_moon_night, &place(), &lighting());
        assert!(night.sky.sun.direction.z < 0.0);
        assert!(
            night.sky.moon.direction.z > 0.5,
            "{}",
            night.sky.moon.direction
        );
        assert!(night.celestial.moon_phase_angle < 0.4);
        let lux = night.picture.illuminance_lux;
        assert!(lux > 0.01 && lux < 1.0, "{lux}");
        // The moon casts the shadows at night, the sun by day.
        let ground = Vec3::new(0.0, 0.0, 2.0);
        assert_eq!(ShadowedLight::of(&night.sky, ground), ShadowedLight::Moon);
        let day = SceneLight::at(FIXED_AFTERNOON, &place(), &lighting());
        assert_eq!(ShadowedLight::of(&day.sky, ground), ShadowedLight::Sun);
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn the_lighting_values_reach_the_picture() {
        let mut values = lighting();
        values.exposure.night_darkness = 0.25;
        values.bloom.intensity = 2.0;
        values.bloom.blurs.truncate(2);
        values.sky_occlusion.rays_per_pixel = 5;
        values.sky_occlusion.normal_threshold = 45.0;
        values.shadows.far_distance = 800.0;
        values.shadows.contact_length = 0.0;
        values.shadows.filter_radius = 3.5;
        values.lights.priority_shadows = 3;
        values.lights.nearest_shadows = 5;
        values.lights.filter_radius = 1.25;
        let light = SceneLight::at(FIXED_AFTERNOON, &place(), &values);
        assert_eq!(light.sky_occlusion.rays_per_pixel, 5);
        assert_eq!(light.sky_occlusion.normal_threshold_degrees, 45.0);
        assert_eq!(
            light.sky_occlusion.max_distance,
            values.sky_occlusion.max_distance
        );
        assert!(light.sky_occlusion.enabled);
        let indirect = &values.indirect_light;
        assert_eq!(light.indirect_light.enabled, indirect.enabled);
        assert_eq!(light.indirect_light.grid_probes, indirect.grid_probes);
        assert_eq!(light.indirect_light.grid_count, indirect.spacings.len());
        assert_eq!(
            &light.indirect_light.spacings[..indirect.spacings.len()],
            indirect.spacings.as_slice()
        );
        assert_eq!(light.indirect_light.rays_per_probe, indirect.rays_per_probe);
        assert_eq!(light.indirect_light.rays_per_frame, indirect.rays_per_frame);
        assert_eq!(light.indirect_light.reaction_time, indirect.reaction_time);
        assert_eq!(light.indirect_light.ray_distance, indirect.ray_distance);
        assert_eq!(light.indirect_light.normal_bias, indirect.normal_bias);
        assert_eq!(light.indirect_light.view_bias, indirect.view_bias);
        assert_eq!(
            light.indirect_light.sources,
            ProbeSources {
                lamps: indirect.bounces.lamps,
                emissive: indirect.bounces.emissive,
            }
        );
        assert_eq!(light.indirect_light.reflections, indirect.reflections);
        assert!(!light.indirect_light.settles);
        assert_eq!(light.shadows.far_distance, 800.0);
        assert_eq!(light.shadows.contact_length, 0.0);
        assert_eq!(light.shadows.filter_radius, 3.5);
        assert_eq!(light.shadows.cascade_ends, values.shadows.cascade_ends);
        assert_eq!(light.shadows.far_interval, values.shadows.far_interval);
        assert_eq!(
            (light.shadows.depth_bias, light.shadows.normal_bias),
            (values.shadows.depth_bias, values.shadows.normal_bias)
        );
        assert_eq!(
            (
                light.light_shadows.priority_shadows,
                light.light_shadows.nearest_shadows
            ),
            (3, 5)
        );
        assert_eq!(light.light_shadows.filter_radius, 1.25);
        assert_eq!(
            (
                light.light_shadows.depth_bias,
                light.light_shadows.normal_bias
            ),
            (values.lights.depth_bias, values.lights.normal_bias)
        );
        assert_eq!(light.picture.exposure.night_darkness, 0.25);
        assert_eq!(light.picture.bloom.intensity, 2.0);
        assert_eq!(
            light.picture.bloom.blurs[0].size,
            values.bloom.blurs[0].size
        );
        assert_eq!(
            light.picture.bloom.blurs[1].weight,
            values.bloom.blurs[1].weight
        );
        assert!(
            light.picture.bloom.blurs[2..]
                .iter()
                .all(|blur| blur.weight == 0.0)
        );
    }
}
