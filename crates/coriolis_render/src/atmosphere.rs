//! The atmosphere of the Earth as Unreal's Sky Atmosphere computes it:
//! Sébastien Hillaire's model ("A Scalable and Production Ready Sky and
//! Atmosphere Rendering Technique", 2020), in physical units.
//!
//! Air scatters light by Rayleigh scattering (the blue of the day), haze by
//! Mie scattering (the white glow around the sun and at the horizon), and
//! ozone absorbs a little red and green (the blue hour). The sun and the
//! moon light the scene through it, reddened as their light crosses more
//! air near the horizon, and it lights the scene in turn as the sky.
//!
//! The graphics card computes the model in its shaders, as tables
//! (`shaders/sky.slang`): what crosses the air from any height in any
//! direction (transmittance), the light scattered more than once
//! (multiple scattering), the sky seen from the camera, and the haze
//! between the camera and what it sees (aerial perspective). The same model
//! is written here, with the same tables and the same steps, so that it is
//! tested without a graphics card, and so that the program can know how
//! much light reaches the ground, which exposure follows.
//!
//! Distances in the model are in kilometres, scattering in inverse
//! kilometres. Illuminance is in lux and radiance in candelas per square
//! metre (nits), the unit of an emissive surface.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

use coriolis_core::math::{Vec2, Vec3};

use crate::interface::{
    MULTIPLE_SCATTERING_AZIMUTHS, MULTIPLE_SCATTERING_RINGS, MULTIPLE_SCATTERING_SIZE,
    MULTIPLE_SCATTERING_STEPS, SKY_VIEW_STEPS, TRANSMITTANCE_HEIGHT, TRANSMITTANCE_STEPS,
    TRANSMITTANCE_WIDTH,
};

/// Radius of the Earth, in kilometres: where the ground is.
pub const BOTTOM_RADIUS_KM: f32 = 6360.0;

/// Height of the atmosphere above the ground, in kilometres, as Unreal's
/// default: beyond it the air is too thin to matter.
pub const ATMOSPHERE_HEIGHT_KM: f32 = 60.0;

/// Radius of the top of the atmosphere, in kilometres.
pub const TOP_RADIUS_KM: f32 = BOTTOM_RADIUS_KM + ATMOSPHERE_HEIGHT_KM;

/// Rayleigh scattering of the air at the ground, per kilometre, for red,
/// green and blue: Unreal's default (0.175287, 0.409607, 1) times 0.0331.
pub const RAYLEIGH_SCATTERING: Vec3 = Vec3::new(0.005_802, 0.013_558, 0.033_1);

/// Height over which the density of the air falls by e, in kilometres.
pub const RAYLEIGH_SCALE_HEIGHT_KM: f32 = 8.0;

/// Mie scattering of the haze at the ground, per kilometre, the same for
/// every colour: Unreal's default.
pub const MIE_SCATTERING: f32 = 0.003_996;

/// Mie absorption of the haze at the ground, per kilometre.
pub const MIE_ABSORPTION: f32 = 0.000_444;

/// Height over which the density of the haze falls by e, in kilometres.
pub const MIE_SCALE_HEIGHT_KM: f32 = 1.2;

/// How much the haze scatters forward, from 0 (evenly) to 1 (straight on):
/// what makes the glow around the sun.
pub const MIE_ANISOTROPY: f32 = 0.8;

/// Absorption of the ozone layer where it is densest, per kilometre.
pub const OZONE_ABSORPTION: Vec3 = Vec3::new(0.000_650, 0.001_881, 0.000_085);

/// Altitude where the ozone layer is densest, in kilometres; its density
/// falls linearly to nothing on either side.
pub const OZONE_PEAK_ALTITUDE_KM: f32 = 25.0;

/// How far above and below its peak the ozone layer reaches, in
/// kilometres.
pub const OZONE_HALF_WIDTH_KM: f32 = 15.0;

/// Share of the light the ground reflects, as Unreal's default: the light
/// the ground sends back up into the sky and onto surfaces facing down.
pub const GROUND_ALBEDO: f32 = 0.4;

/// Luminance of the moonless night sky's own glow above the air, in nits:
/// the airglow of the upper atmosphere, the zodiacal light and the light of
/// the stars too faint to be told apart, spread evenly over the sky. A dark
/// site measures 21.6 to 22 magnitudes per square arcsecond at the zenith
/// (Leinert and others, "The 1997 reference of diffuse night sky
/// brightness"), 1.7e-4 to 2.5e-4 nits by L = 10.8e4 x 10^(-0.4 m), and
/// brighter towards the horizon; through the air this gives a horizontal
/// surface about 0.001 lux, the usual figure of a clear moonless night.
pub const NIGHT_SKY_LUMINANCE: f32 = 3.0e-4;

/// Colour of that glow, of luminance one: slightly blue, as a night sky
/// looks to the eye.
const NIGHT_SKY_COLOUR: [f32; 3] = [0.8, 1.0, 1.59];

/// Radiance of the night sky's own glow above the air, in nits, red, green
/// and blue: it comes from beyond the air, which dims it as it dims the
/// sun, and the ground reflects it. It is too faint to change the day.
pub const NIGHT_SKY_RADIANCE: Vec3 = Vec3::new(
    NIGHT_SKY_COLOUR[0] * NIGHT_SKY_LUMINANCE,
    NIGHT_SKY_COLOUR[1] * NIGHT_SKY_LUMINANCE,
    NIGHT_SKY_COLOUR[2] * NIGHT_SKY_LUMINANCE,
);

/// Angular radius of the sun's disc, in radians: half of Unreal's default
/// Source Angle of 0.5357 degrees.
pub const SUN_ANGULAR_RADIUS: f32 = 0.267_85 * PI / 180.0;

/// Distance the haze between the camera and what it sees is worked out to,
/// in kilometres; beyond it, it stays as there.
pub const AERIAL_PERSPECTIVE_DISTANCE_KM: f32 = 32.0;

/// Lowest the camera is taken to be above the ground, in kilometres: one
/// metre, so that the horizon stays where it is when the camera goes below
/// the ground of the model.
pub const MIN_CAMERA_ALTITUDE_KM: f32 = 0.001;

/// Metres in a kilometre.
pub const METRES_PER_KM: f32 = 1000.0;

/// Rayleigh's phase function without its angular term: 3 / (16 pi).
const RAYLEIGH_PHASE: f32 = 3.0 / (16.0 * PI);

/// The Cornette-Shanks phase function without its angular terms: 3 / (8 pi).
const MIE_PHASE: f32 = 3.0 / (8.0 * PI);

/// The phase function of a medium that scatters evenly: 1 / (4 pi).
const ISOTROPIC_PHASE: f32 = 1.0 / (4.0 * PI);

/// Exponent of the last term of the Cornette-Shanks phase function.
const MIE_PHASE_EXPONENT: f32 = 1.5;

/// Smallest extinction a step divides by: the air never quite clears, but
/// a sum of zeroes would divide by zero.
const MIN_EXTINCTION: f32 = 1e-9;

/// Position of a sample within its step, or of a texel's centre within the
/// texel, from its start: the middle.
const STEP_MIDDLE: f32 = 0.5;

/// Rings of equal area, from the horizon to the zenith, of the grid over
/// which the light of the sky on a horizontal surface is integrated.
const ILLUMINANCE_RINGS: u32 = 8;

/// Directions per ring of that grid.
const ILLUMINANCE_AZIMUTHS: u32 = 16;

/// Luminance of linear red, green and blue (Rec. 709).
pub(crate) const LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

/// A light that shines through the atmosphere from far beyond it: the sun
/// or the moon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtmosphereLight {
    /// Vector from the scene towards the light, in the axes of the world
    /// (X east, Y north, Z up). The renderer normalises it.
    pub direction: Vec3,
    /// Illuminance it gives a surface facing it above the atmosphere, in
    /// lux: about 120,000 for the sun and 0.26 for a full moon. White: the
    /// atmosphere gives it its colour.
    pub illuminance_lux: f32,
}

impl AtmosphereLight {
    /// The unit vector towards the light, straight up when the light has
    /// no direction.
    #[must_use]
    pub fn unit_direction(&self) -> Vec3 {
        self.direction.try_normalize().unwrap_or(Vec3::Z)
    }
}

/// The two lights of the atmosphere, as Unreal's two atmosphere lights:
/// both scatter in the sky and light the scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyLights {
    /// The sun.
    pub sun: AtmosphereLight,
    /// The moon. Its disc is not drawn yet; its light is.
    pub moon: AtmosphereLight,
}

impl SkyLights {
    /// Both lights, the sun first.
    #[must_use]
    pub fn both(&self) -> [AtmosphereLight; 2] {
        [self.sun, self.moon]
    }
}

/// The illuminance a light gives a surface facing it at `altitude_km`
/// above the ground, once through the atmosphere: red, green and blue, in
/// lux. Nothing when the light is below the horizon of that point.
#[must_use]
pub fn transmitted_illuminance(light: &AtmosphereLight, altitude_km: f32) -> Vec3 {
    let origin = Vec3::Z * (BOTTOM_RADIUS_KM + altitude_km.max(MIN_CAMERA_ALTITUDE_KM));
    let direction = light.unit_direction();
    if is_shadowed_by_the_ground(origin, direction) {
        Vec3::ZERO
    } else {
        light.illuminance_lux * transmittance_to_top(origin, direction)
    }
}

/// Illuminance of a horizontal surface on the ground under `lights`, in
/// lux: the sun and the moon through the atmosphere, and the light of the
/// whole sky, its night glow included. What an incident-light meter on the
/// ground reads, which the base of exposure follows.
#[must_use]
pub fn horizontal_illuminance(lights: &SkyLights) -> f32 {
    horizontal_illuminance_with(tables(), lights, NIGHT_SKY_RADIANCE)
}

/// [`horizontal_illuminance`] from given tables under a night sky of
/// `night_sky` nits.
fn horizontal_illuminance_with(tables: &Tables, lights: &SkyLights, night_sky: Vec3) -> f32 {
    let direct: Vec3 = lights
        .both()
        .iter()
        .map(|light| {
            transmitted_illuminance(light, MIN_CAMERA_ALTITUDE_KM)
                * light.unit_direction().z.max(0.0)
        })
        .sum();
    let mut sky = Vec3::ZERO;
    for ring in 0..ILLUMINANCE_RINGS {
        let up = cell_centre(ring, ILLUMINANCE_RINGS);
        let across = (1.0 - up * up).sqrt();
        for azimuth in 0..ILLUMINANCE_AZIMUTHS {
            let (sin, cos) = (TAU * cell_centre(azimuth, ILLUMINANCE_AZIMUTHS)).sin_cos();
            let direction = Vec3::new(across * cos, across * sin, up);
            sky += sky_radiance_with(tables, direction, lights, MIN_CAMERA_ALTITUDE_KM, night_sky)
                * up;
        }
    }
    // Each direction stands for an equal share of the hemisphere, 2 pi.
    sky *= TAU / as_f32(ILLUMINANCE_RINGS * ILLUMINANCE_AZIMUTHS);
    luminance(direct + sky)
}

/// Radiance of the sky seen from `altitude_km` above the ground along
/// `view`, in nits, red, green and blue, without the discs of the sun and
/// the moon: the light the lights scatter towards the eye along the way,
/// once and more than once, the night sky's glow through the air, and below
/// the horizon the light the ground reflects. As the graphics card works
/// out its table of the sky seen from the camera.
#[must_use]
pub fn sky_radiance(view: Vec3, lights: &SkyLights, altitude_km: f32) -> Vec3 {
    sky_radiance_with(tables(), view, lights, altitude_km, NIGHT_SKY_RADIANCE)
}

/// The luminance of a linear colour.
#[must_use]
pub fn luminance(colour: Vec3) -> f32 {
    colour.dot(LUMINANCE)
}

/// What the air holds at one altitude.
struct Medium {
    /// Light scattered per kilometre, Rayleigh and Mie together.
    scattering: Vec3,
    /// Of it, Rayleigh's.
    rayleigh: Vec3,
    /// Of it, Mie's.
    mie: f32,
    /// Light lost per kilometre, scattered or absorbed.
    extinction: Vec3,
}

/// The air at `altitude_km` above the ground.
fn medium(altitude_km: f32) -> Medium {
    let altitude = altitude_km.max(0.0);
    let rayleigh = RAYLEIGH_SCATTERING * (-altitude / RAYLEIGH_SCALE_HEIGHT_KM).exp();
    let mie_density = (-altitude / MIE_SCALE_HEIGHT_KM).exp();
    let mie = MIE_SCATTERING * mie_density;
    let mie_extinction = (MIE_SCATTERING + MIE_ABSORPTION) * mie_density;
    let ozone = OZONE_ABSORPTION
        * (1.0 - (altitude - OZONE_PEAK_ALTITUDE_KM).abs() / OZONE_HALF_WIDTH_KM).max(0.0);
    Medium {
        scattering: rayleigh + Vec3::splat(mie),
        rayleigh,
        mie,
        extinction: rayleigh + Vec3::splat(mie_extinction) + ozone,
    }
}

/// Distance along unit `direction` from `origin` to the sphere of `radius`
/// around the centre of the Earth, the nearest ahead; none when the ray
/// misses it or it lies behind.
fn ray_sphere(origin: Vec3, direction: Vec3, radius: f32) -> Option<f32> {
    let b = origin.dot(direction);
    let c = origin.length_squared() - radius * radius;
    let discriminant = b * b - c;
    if discriminant < 0.0 {
        return None;
    }
    let root = discriminant.sqrt();
    let (near, far) = (-b - root, -b + root);
    if near >= 0.0 {
        Some(near)
    } else if far >= 0.0 {
        Some(far)
    } else {
        None
    }
}

/// Whether the ground hides the light along unit `direction` from `point`,
/// on the ground or above it: whether the light is below the horizon of the
/// point. Worked out from angles rather than by meeting the ground, so that
/// a point on the ground is never shadowed by the ground it stands on.
fn is_shadowed_by_the_ground(point: Vec3, direction: Vec3) -> bool {
    let radius = point.length();
    let below_ground = BOTTOM_RADIUS_KM / radius;
    let horizon = -(1.0 - below_ground * below_ground).max(0.0).sqrt();
    point.dot(direction) / radius < horizon
}

/// What crosses the air from `origin` along unit `direction` to the top of
/// the atmosphere, marched in [`TRANSMITTANCE_STEPS`] steps, whether or not
/// the ground is in the way: as the graphics card fills its table.
fn transmittance_to_top(origin: Vec3, direction: Vec3) -> Vec3 {
    let length = ray_sphere(origin, direction, TOP_RADIUS_KM).unwrap_or(0.0);
    let step = length / as_f32(TRANSMITTANCE_STEPS);
    let depth: Vec3 = (0..TRANSMITTANCE_STEPS)
        .map(|index| {
            let point = origin + direction * (step * (as_f32(index) + STEP_MIDDLE));
            medium(point.length() - BOTTOM_RADIUS_KM).extinction * step
        })
        .sum();
    (-depth).exp()
}

/// The length of the horizontal path from the ground to the top of the
/// atmosphere, in kilometres.
fn horizon_path() -> f32 {
    (TOP_RADIUS_KM * TOP_RADIUS_KM - BOTTOM_RADIUS_KM * BOTTOM_RADIUS_KM).sqrt()
}

/// Bruneton's coordinates in the table of transmittance of a point at
/// `radius` from the centre of the Earth looking along a direction whose
/// cosine with the vertical is `cos_zenith`: the share of the way from the
/// shortest to the longest path to the top, then the share of the way from
/// the ground to the top, both from 0 to 1, for rays that do not meet the
/// ground. As `transmittance_uv` in `atmosphere.slang`.
#[must_use]
pub(crate) fn transmittance_uv(radius: f32, cos_zenith: f32) -> Vec2 {
    let horizon = horizon_path();
    let rho = (radius * radius - BOTTOM_RADIUS_KM * BOTTOM_RADIUS_KM)
        .max(0.0)
        .sqrt();
    let discriminant =
        radius * radius * (cos_zenith * cos_zenith - 1.0) + TOP_RADIUS_KM * TOP_RADIUS_KM;
    let distance = (-radius * cos_zenith + discriminant.max(0.0).sqrt()).max(0.0);
    let shortest = TOP_RADIUS_KM - radius;
    let longest = rho + horizon;
    Vec2::new((distance - shortest) / (longest - shortest), rho / horizon)
}

/// The radius and cosine of zenith `transmittance_uv` gives `uv`.
#[must_use]
pub(crate) fn transmittance_parameters(uv: Vec2) -> (f32, f32) {
    let horizon = horizon_path();
    let rho = horizon * uv.y;
    let radius = (rho * rho + BOTTOM_RADIUS_KM * BOTTOM_RADIUS_KM).sqrt();
    let shortest = TOP_RADIUS_KM - radius;
    let longest = rho + horizon;
    let distance = shortest + uv.x * (longest - shortest);
    let cos_zenith = if distance <= 0.0 {
        1.0
    } else {
        ((horizon * horizon - rho * rho - distance * distance) / (2.0 * radius * distance))
            .clamp(-1.0, 1.0)
    };
    (radius, cos_zenith)
}

/// The texture coordinate of the texel centre that stands for `unit` of
/// the way along a side of `size` texels: the first texel's centre for 0,
/// the last's for 1, so that the values at both ends are in the table.
#[must_use]
pub(crate) fn texel_centred(unit: f32, size: u32) -> f32 {
    let size = as_f32(size);
    (unit * (size - 1.0) + STEP_MIDDLE) / size
}

/// The share of the way `coordinate` stands for: the reverse of
/// [`texel_centred`].
#[must_use]
pub(crate) fn unit_from_texel(coordinate: f32, size: u32) -> f32 {
    let size = as_f32(size);
    (coordinate * size - STEP_MIDDLE) / (size - 1.0)
}

/// Rayleigh's phase function at the cosine of the angle of scattering.
fn rayleigh_phase(cosine: f32) -> f32 {
    RAYLEIGH_PHASE * (1.0 + cosine * cosine)
}

/// The Cornette-Shanks phase function of the haze at the cosine of the
/// angle of scattering, as Hillaire's.
fn mie_phase(cosine: f32) -> f32 {
    let g = MIE_ANISOTROPY;
    let g2 = g * g;
    MIE_PHASE * (1.0 - g2) * (1.0 + cosine * cosine)
        / ((2.0 + g2) * (1.0 + g2 - 2.0 * g * cosine).powf(MIE_PHASE_EXPONENT))
}

/// A table of colours sampled with bilinear filtering, its edges clamped,
/// as the graphics card samples its own.
struct Table {
    width: u32,
    height: u32,
    texels: Vec<Vec3>,
}

impl Table {
    /// Fills a table of `width` by `height` texels with `texel` of the
    /// coordinates of each texel's centre.
    fn build(width: u32, height: u32, texel: impl Fn(Vec2) -> Vec3) -> Self {
        let texels = (0..height)
            .flat_map(|row| (0..width).map(move |column| (column, row)))
            .map(|(column, row)| {
                texel(Vec2::new(
                    cell_centre(column, width),
                    cell_centre(row, height),
                ))
            })
            .collect();
        Self {
            width,
            height,
            texels,
        }
    }

    /// The table at `uv`, filtered between its four nearest texels.
    fn sample(&self, uv: Vec2) -> Vec3 {
        let size = Vec2::new(as_f32(self.width), as_f32(self.height));
        let position = (uv * size - STEP_MIDDLE).clamp(Vec2::ZERO, size - 1.0);
        let base = position.floor();
        let weight = position - base;
        let (column, row) = (index_of(base.x), index_of(base.y));
        let (last_column, last_row) = (self.width as usize - 1, self.height as usize - 1);
        let (next_column, next_row) = ((column + 1).min(last_column), (row + 1).min(last_row));
        let at = |column: usize, row: usize| self.texels[row * self.width as usize + column];
        let top = at(column, row).lerp(at(next_column, row), weight.x);
        let bottom = at(column, next_row).lerp(at(next_column, next_row), weight.x);
        top.lerp(bottom, weight.y)
    }

    /// What crosses the air from `point` towards unit `direction`, from a
    /// table of transmittance: nothing when the ground hides it.
    fn transmittance(&self, point: Vec3, direction: Vec3) -> Vec3 {
        if is_shadowed_by_the_ground(point, direction) {
            return Vec3::ZERO;
        }
        let radius = point.length();
        self.sample(transmittance_uv(radius, point.dot(direction) / radius))
    }
}

/// A coordinate of a texel, already clamped to its table, as an index.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the coordinate is a whole number from 0 to the side of a small table"
)]
fn index_of(coordinate: f32) -> usize {
    coordinate.max(0.0) as usize
}

/// The two tables the rest of the model reads, as the graphics card fills
/// them once.
struct Tables {
    /// What crosses the air to the top, by `transmittance_uv`.
    transmittance: Table,
    /// The light scattered more than once, for an illuminance of one lux,
    /// by the cosine of the light's zenith across and the altitude down.
    multiple_scattering: Table,
}

impl Tables {
    /// The light scattered more than once at `point` for a light along unit
    /// `direction` of one lux.
    fn multiple_scattering(&self, point: Vec3, direction: Vec3) -> Vec3 {
        let radius = point.length();
        let cos_zenith = point.dot(direction) / radius;
        let uv = Vec2::new(
            texel_centred(f32::midpoint(cos_zenith, 1.0), MULTIPLE_SCATTERING_SIZE),
            texel_centred(
                ((radius - BOTTOM_RADIUS_KM) / ATMOSPHERE_HEIGHT_KM).clamp(0.0, 1.0),
                MULTIPLE_SCATTERING_SIZE,
            ),
        );
        self.multiple_scattering.sample(uv)
    }
}

/// The tables, filled the first time they are needed.
fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let transmittance = Table::build(TRANSMITTANCE_WIDTH, TRANSMITTANCE_HEIGHT, |uv| {
            let (radius, cos_zenith) = transmittance_parameters(uv);
            transmittance_to_top(Vec3::Z * radius, direction_at_zenith_cosine(cos_zenith))
        });
        let multiple_scattering =
            Table::build(MULTIPLE_SCATTERING_SIZE, MULTIPLE_SCATTERING_SIZE, |uv| {
                let cos_zenith = 2.0 * unit_from_texel(uv.x, MULTIPLE_SCATTERING_SIZE) - 1.0;
                let altitude =
                    unit_from_texel(uv.y, MULTIPLE_SCATTERING_SIZE) * ATMOSPHERE_HEIGHT_KM;
                multiple_scattering_texel(&transmittance, cos_zenith, altitude)
            });
        Tables {
            transmittance,
            multiple_scattering,
        }
    })
}

/// The unit direction in the plane of X and Z whose cosine with Z is
/// `cos_zenith`, towards X.
fn direction_at_zenith_cosine(cos_zenith: f32) -> Vec3 {
    Vec3::new(
        (1.0 - cos_zenith * cos_zenith).max(0.0).sqrt(),
        0.0,
        cos_zenith,
    )
}

/// Hillaire's multiple scattering for a light of one lux whose cosine with
/// the zenith is `cos_zenith`, at `altitude_km`: the light scattered twice
/// that reaches the point from every direction, evenly, times the sum of
/// the geometric series of every further order. As
/// `multiple_scattering_main` in `sky.slang`.
fn multiple_scattering_texel(transmittance: &Table, cos_zenith: f32, altitude_km: f32) -> Vec3 {
    let origin = Vec3::Z * (BOTTOM_RADIUS_KM + altitude_km.max(MIN_CAMERA_ALTITUDE_KM));
    let light = direction_at_zenith_cosine(cos_zenith);
    let mut second_order = Vec3::ZERO;
    let mut transfer = Vec3::ZERO;
    for ring in 0..MULTIPLE_SCATTERING_RINGS {
        let up = 2.0 * cell_centre(ring, MULTIPLE_SCATTERING_RINGS) - 1.0;
        let across = (1.0 - up * up).sqrt();
        for azimuth in 0..MULTIPLE_SCATTERING_AZIMUTHS {
            let (sin, cos) = (TAU * cell_centre(azimuth, MULTIPLE_SCATTERING_AZIMUTHS)).sin_cos();
            let direction = Vec3::new(across * cos, across * sin, up);
            let (light_part, transfer_part) =
                multiple_scattering_ray(transmittance, origin, direction, light);
            second_order += light_part;
            transfer += transfer_part;
        }
    }
    let count = as_f32(MULTIPLE_SCATTERING_RINGS * MULTIPLE_SCATTERING_AZIMUTHS);
    (second_order / count) / (Vec3::ONE - transfer / count)
}

/// Along one ray of the multiple scattering: the light of one lux scattered
/// once evenly towards the point, the ground's included, and the share of
/// light the air along it scatters towards the point.
fn multiple_scattering_ray(
    transmittance: &Table,
    origin: Vec3,
    direction: Vec3,
    light: Vec3,
) -> (Vec3, Vec3) {
    let (length, meets_ground) = march_length(origin, direction);
    let step = length / as_f32(MULTIPLE_SCATTERING_STEPS);
    let mut throughput = Vec3::ONE;
    let mut scattered = Vec3::ZERO;
    let mut transfer = Vec3::ZERO;
    for index in 0..MULTIPLE_SCATTERING_STEPS {
        let point = origin + direction * (step * (as_f32(index) + STEP_MIDDLE));
        let air = medium(point.length() - BOTTOM_RADIUS_KM);
        let extinction = air.extinction.max(Vec3::splat(MIN_EXTINCTION));
        let through_step = (-extinction * step).exp();
        let source = air.scattering * ISOTROPIC_PHASE * transmittance.transmittance(point, light);
        scattered += throughput * (source - source * through_step) / extinction;
        transfer += throughput * (air.scattering - air.scattering * through_step) / extinction;
        throughput *= through_step;
    }
    if meets_ground {
        let ground = origin + direction * length;
        scattered += throughput
            * transmittance.transmittance(ground, light)
            * ground.normalize().dot(light).max(0.0)
            * GROUND_ALBEDO
            / PI;
    }
    (scattered, transfer)
}

/// How far a ray from `origin` along unit `direction` goes through the air:
/// to the ground when it meets it, which it says, else to the top.
fn march_length(origin: Vec3, direction: Vec3) -> (f32, bool) {
    match ray_sphere(origin, direction, BOTTOM_RADIUS_KM) {
        Some(ground) => (ground, true),
        None => (
            ray_sphere(origin, direction, TOP_RADIUS_KM).unwrap_or(0.0),
            false,
        ),
    }
}

/// [`sky_radiance`] from given tables under a night sky of `night_sky`
/// nits, marched in [`SKY_VIEW_STEPS`] steps as the graphics card marches
/// its table of the sky.
fn sky_radiance_with(
    tables: &Tables,
    view: Vec3,
    lights: &SkyLights,
    altitude_km: f32,
    night_sky: Vec3,
) -> Vec3 {
    let origin = Vec3::Z * (BOTTOM_RADIUS_KM + altitude_km.max(MIN_CAMERA_ALTITUDE_KM));
    let view = view.try_normalize().unwrap_or(Vec3::Z);
    let (length, meets_ground) = march_length(origin, view);
    let step = length / as_f32(SKY_VIEW_STEPS);
    let lights = lights.both();
    let mut throughput = Vec3::ONE;
    let mut radiance = Vec3::ZERO;
    for index in 0..SKY_VIEW_STEPS {
        let point = origin + view * (step * (as_f32(index) + STEP_MIDDLE));
        let air = medium(point.length() - BOTTOM_RADIUS_KM);
        let extinction = air.extinction.max(Vec3::splat(MIN_EXTINCTION));
        let through_step = (-extinction * step).exp();
        let mut source = Vec3::ZERO;
        for light in &lights {
            let direction = light.unit_direction();
            let cosine = view.dot(direction);
            let phase =
                air.rayleigh * rayleigh_phase(cosine) + Vec3::splat(air.mie * mie_phase(cosine));
            source += light.illuminance_lux
                * (tables.transmittance.transmittance(point, direction) * phase
                    + tables.multiple_scattering(point, direction) * air.scattering);
        }
        radiance += throughput * (source - source * through_step) / extinction;
        throughput *= through_step;
    }
    if meets_ground {
        let ground = origin + view * length;
        let up = ground.normalize();
        for light in &lights {
            let direction = light.unit_direction();
            radiance += throughput
                * light.illuminance_lux
                * tables.transmittance.transmittance(ground, direction)
                * up.dot(direction).max(0.0)
                * GROUND_ALBEDO
                / PI;
        }
        // The night sky lights the ground as an even sky of its radiance
        // dimmed as through the air straight up: pi times it, of which the
        // ground sends back its share over pi.
        radiance +=
            throughput * night_sky * tables.transmittance.transmittance(ground, up) * GROUND_ALBEDO;
    } else {
        // Beyond the air, the night sky's glow, dimmed by the air crossed.
        radiance += throughput * night_sky;
    }
    radiance
}

/// Where the centre of cell `index` of `count` lies, from 0 to 1.
fn cell_centre(index: u32, count: u32) -> f32 {
    (as_f32(index) + STEP_MIDDLE) / as_f32(count)
}

/// A count as a float.
#[expect(
    clippy::cast_precision_loss,
    reason = "counts of texels, cells and steps stay below 2^24, where floats are exact"
)]
fn as_f32(count: u32) -> f32 {
    count as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Illuminance of the sun above the atmosphere, in lux.
    const SUN_LUX: f32 = 120_000.0;

    /// Illuminance of a full moon above the atmosphere, in lux.
    const MOON_LUX: f32 = 0.26;

    /// A light at `elevation` degrees above the horizon, towards +X.
    fn light_at(elevation: f32, illuminance_lux: f32) -> AtmosphereLight {
        let (sin, cos) = elevation.to_radians().sin_cos();
        AtmosphereLight {
            direction: Vec3::new(cos, 0.0, sin),
            illuminance_lux,
        }
    }

    /// The sun at `elevation` degrees, and no moon.
    fn sun_at(elevation: f32) -> SkyLights {
        SkyLights {
            sun: light_at(elevation, SUN_LUX),
            moon: light_at(-90.0, 0.0),
        }
    }

    /// A unit direction at `elevation` degrees above the horizon and
    /// `azimuth` degrees from +X towards +Y.
    fn looking(elevation: f32, azimuth: f32) -> Vec3 {
        let (sin_elevation, cos_elevation) = elevation.to_radians().sin_cos();
        let (sin_azimuth, cos_azimuth) = azimuth.to_radians().sin_cos();
        Vec3::new(
            cos_elevation * cos_azimuth,
            cos_elevation * sin_azimuth,
            sin_elevation,
        )
    }

    /// Where the table of the sky seen from a camera at `view_height` from the
    /// centre of the Earth holds unit `view`, as shares of the way from 0 to 1:
    /// across, the azimuth from east towards north, a turn over the width;
    /// down, the zenith at the top, the horizon in the middle, the nadir at the
    /// bottom, with more rows near the horizon (Hillaire's). As
    /// `sky_view_unit` in `atmosphere.slang`.
    fn sky_view_unit(view: Vec3, view_height: f32) -> Vec2 {
        let (zenith_horizon, beta) = horizon_angles(view_height);
        let zenith = view.z.clamp(-1.0, 1.0).acos();
        let down = if zenith < zenith_horizon {
            let coordinate = 1.0 - (1.0 - zenith / zenith_horizon).max(0.0).sqrt();
            coordinate * STEP_MIDDLE
        } else {
            let coordinate = ((zenith - zenith_horizon) / beta).max(0.0).sqrt();
            coordinate * STEP_MIDDLE + STEP_MIDDLE
        };
        let azimuth = view.y.atan2(view.x).rem_euclid(TAU) / TAU;
        Vec2::new(azimuth, down.min(1.0))
    }

    /// The unit direction `sky_view_unit` gives `unit`.
    fn sky_view_direction(unit: Vec2, view_height: f32) -> Vec3 {
        let (zenith_horizon, beta) = horizon_angles(view_height);
        let zenith = if unit.y < STEP_MIDDLE {
            let coordinate = 1.0 - unit.y / STEP_MIDDLE;
            zenith_horizon * (1.0 - coordinate * coordinate)
        } else {
            let coordinate = unit.y / STEP_MIDDLE - 1.0;
            zenith_horizon + beta * coordinate * coordinate
        };
        let (sin_zenith, cos_zenith) = zenith.sin_cos();
        let (sin_azimuth, cos_azimuth) = (TAU * unit.x).sin_cos();
        Vec3::new(
            sin_zenith * cos_azimuth,
            sin_zenith * sin_azimuth,
            cos_zenith,
        )
    }

    /// The angle between the zenith and the horizon seen from `view_height`
    /// from the centre of the Earth, and the angle between the horizon and the
    /// nadir.
    fn horizon_angles(view_height: f32) -> (f32, f32) {
        let horizon = (view_height * view_height - BOTTOM_RADIUS_KM * BOTTOM_RADIUS_KM)
            .max(0.0)
            .sqrt();
        let beta = (horizon / view_height).clamp(-1.0, 1.0).acos();
        (PI - beta, beta)
    }

    /// How blue a colour is: its blue over its red.
    fn blueness(colour: Vec3) -> f32 {
        colour.z / colour.x
    }

    #[test]
    fn transmittance_stays_between_zero_and_one_and_falls_through_more_air() {
        let ground = Vec3::Z * (BOTTOM_RADIUS_KM + MIN_CAMERA_ALTITUDE_KM);
        let mountain = Vec3::Z * (BOTTOM_RADIUS_KM + 3.0);
        let mut previous = Vec3::ONE;
        for elevation in [90.0, 60.0, 30.0, 10.0, 3.0, 0.5] {
            let direction = looking(elevation, 0.0);
            let through = transmittance_to_top(ground, direction);
            assert!(through.cmpgt(Vec3::ZERO).all() && through.cmple(Vec3::ONE).all());
            assert!(through.cmplt(previous).all(), "{elevation}: {through}");
            // Blue is lost first: the light reddens near the horizon.
            assert!(through.z < through.x, "{elevation}: {through}");
            // Less air above a mountain lets more through.
            assert!(
                transmittance_to_top(mountain, direction)
                    .cmpgt(through)
                    .all()
            );
            // The table the shaders read holds the same.
            let table = tables().transmittance.transmittance(ground, direction);
            assert!(
                (table - through).abs().max_element() < 0.01,
                "{elevation}: {table} against {through}"
            );
            previous = through;
        }
        let below = light_at(-1.0, SUN_LUX);
        assert_eq!(transmitted_illuminance(&below, 0.0), Vec3::ZERO);
    }

    #[test]
    fn the_coordinates_of_the_tables_give_back_what_they_stand_for() {
        // At the very top every ray going up has no air left to cross: the
        // coordinates hold from just below it.
        for altitude in [0.0, 1.0, 20.0, ATMOSPHERE_HEIGHT_KM - 1.0] {
            let radius = BOTTOM_RADIUS_KM + altitude;
            for cos_zenith in [1.0, 0.7, 0.2, 0.0] {
                let uv = transmittance_uv(radius, cos_zenith);
                assert!(uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE + 1e-4).all());
                let (found_radius, found_cosine) = transmittance_parameters(uv);
                assert!(
                    (found_radius - radius).abs() < 0.01,
                    "{altitude} {cos_zenith}"
                );
                assert!(
                    (found_cosine - cos_zenith).abs() < 0.01,
                    "{altitude} {cos_zenith}"
                );
            }
        }
        let height = BOTTOM_RADIUS_KM + MIN_CAMERA_ALTITUDE_KM;
        for elevation in [89.0, 45.0, 5.0, 0.2, -0.2, -5.0, -60.0] {
            for azimuth in [10.0, 135.0, 300.0] {
                let view = looking(elevation, azimuth);
                let unit = sky_view_unit(view, height);
                let found = sky_view_direction(unit, height);
                assert!(found.dot(view) > 0.9999, "{elevation} {azimuth}: {found}");
            }
        }
        // The horizon is in the middle of the table, above it what is above.
        assert!((sky_view_unit(looking(0.0, 0.0), height).y - STEP_MIDDLE).abs() < 0.01);
        assert!(sky_view_unit(looking(1.0, 0.0), height).y < STEP_MIDDLE);
        for unit in [0.0, 0.3, 1.0] {
            let size = 32;
            assert!((unit_from_texel(texel_centred(unit, size), size) - unit).abs() < 1e-6);
        }
    }

    #[test]
    fn the_sky_is_bluer_up_than_at_the_horizon_by_day() {
        let lights = sun_at(45.0);
        let zenith = sky_radiance(Vec3::Z, &lights, 0.0);
        let horizon = sky_radiance(looking(1.0, 90.0), &lights, 0.0);
        assert!(zenith.z > zenith.y && zenith.y > zenith.x, "{zenith}");
        assert!(
            blueness(zenith) > blueness(horizon),
            "{zenith} against {horizon}"
        );
        // The horizon is brighter than the zenith, the glow of more air.
        assert!(
            luminance(horizon) > luminance(zenith),
            "{horizon} against {zenith}"
        );
    }

    #[test]
    fn the_horizon_is_red_towards_the_setting_sun() {
        let sunset = sun_at(1.0);
        let towards = sky_radiance(looking(2.0, 0.0), &sunset, 0.0);
        let opposite = sky_radiance(looking(2.0, 180.0), &sunset, 0.0);
        assert!(towards.x > towards.z, "{towards}");
        assert!(
            blueness(towards) < blueness(opposite),
            "{towards} against {opposite}"
        );
        let afternoon = sky_radiance(looking(2.0, 0.0), &sun_at(45.0), 0.0);
        assert!(
            blueness(towards) < blueness(afternoon),
            "{towards} against {afternoon}"
        );
        // The sun itself is reddened.
        let light = transmitted_illuminance(&sunset.sun, 0.0);
        assert!(light.x > 2.0 * light.z, "{light}");
    }

    #[test]
    fn the_sky_is_black_with_the_sun_far_below() {
        let night = sun_at(-30.0);
        let tables = tables();
        for view in [Vec3::Z, looking(5.0, 0.0), looking(-5.0, 180.0)] {
            assert!(
                sky_radiance_with(tables, view, &night, 0.0, Vec3::ZERO).max_element() < 1e-6,
                "{view}"
            );
            // Only the night sky's own glow is left, dimmed by the air.
            let glow = sky_radiance(view, &night, 0.0);
            assert!(glow.cmple(NIGHT_SKY_RADIANCE).all(), "{view}: {glow}");
        }
        assert!(horizontal_illuminance_with(tables, &night, Vec3::ZERO) < 1e-6);
        // The moon lights it as dimly as it is bright.
        let moonlit = SkyLights {
            sun: night.sun,
            moon: light_at(45.0, MOON_LUX),
        };
        let scattered = |lights: &SkyLights| {
            luminance(sky_radiance_with(tables, Vec3::Z, lights, 0.0, Vec3::ZERO))
        };
        let ratio = scattered(&moonlit) / scattered(&sun_at(45.0));
        assert!((ratio * SUN_LUX / MOON_LUX - 1.0).abs() < 0.01, "{ratio}");
    }

    #[test]
    fn the_light_of_the_sky_goes_down_smoothly_with_the_sun() {
        // From 10 degrees above the horizon to 8 below, by quarters of a
        // degree: further down, the whole 60 km of air the model holds is
        // in the shadow of the Earth and the night falls faster than on
        // Earth.
        let mut previous = horizontal_illuminance(&sun_at(10.0));
        let steps = 72;
        for step in 1..=steps {
            let elevation = 10.0 - 18.0 * as_f32(step) / as_f32(steps);
            let illuminance = horizontal_illuminance(&sun_at(elevation));
            assert!(illuminance > 0.0 && illuminance < previous, "{elevation}");
            // No jump, as the sun crosses the horizon in particular.
            assert!(
                illuminance > 0.5 * previous,
                "{elevation}: {illuminance} after {previous}"
            );
            previous = illuminance;
        }
        // Sunset and the end of civil twilight, as on Earth.
        assert!((400.0..2000.0).contains(&horizontal_illuminance(&sun_at(0.0))));
        assert!((1.0..10.0).contains(&horizontal_illuminance(&sun_at(-6.0))));
    }

    #[test]
    fn the_sky_changes_smoothly_from_the_horizon_to_the_zenith() {
        let lights = sun_at(20.0);
        for azimuth in [0.0, 90.0, 180.0] {
            let mut previous = sky_radiance(looking(0.5, azimuth), &lights, 0.0);
            for step in 2..180 {
                let elevation = 0.5 * as_f32(step);
                let radiance = sky_radiance(looking(elevation, azimuth), &lights, 0.0);
                let change = ((radiance - previous) / previous).abs().max_element();
                assert!(
                    change < 0.15,
                    "{azimuth} {elevation}: {radiance} after {previous}"
                );
                previous = radiance;
            }
        }
    }

    #[test]
    fn a_moonless_night_lights_the_ground_by_its_own_glow_alone() {
        let colour = Vec3::from_array(NIGHT_SKY_COLOUR);
        assert!((luminance(colour) - 1.0).abs() < 1e-3);
        assert!(colour.z > colour.y && colour.y > colour.x, "slightly blue");
        // About 0.001 lux, the usual figure of a clear moonless night.
        let moonless = horizontal_illuminance(&sun_at(-30.0));
        assert!((0.0004..0.003).contains(&moonless), "{moonless}");
        // Brightest straight up, where the least air dims it, and the ground
        // below the horizon reflects its share of it.
        let night = sun_at(-30.0);
        let zenith = luminance(sky_radiance(Vec3::Z, &night, 0.0));
        let horizon = luminance(sky_radiance(looking(2.0, 0.0), &night, 0.0));
        let ground = luminance(sky_radiance(looking(-30.0, 0.0), &night, 0.0));
        assert!(zenith > horizon && horizon > 0.0, "{zenith} {horizon}");
        let reflected = ground / (moonless / PI);
        assert!((reflected - GROUND_ALBEDO).abs() < 0.1, "{reflected}");
        assert!(zenith > 0.8 * NIGHT_SKY_LUMINANCE, "{zenith}");
    }

    #[test]
    fn the_night_glow_leaves_the_day_and_dusk_as_they_were() {
        let tables = tables();
        for elevation in [60.0, 10.0, 0.0, -3.0] {
            let lights = sun_at(elevation);
            let with = horizontal_illuminance(&lights);
            let without = horizontal_illuminance_with(tables, &lights, Vec3::ZERO);
            assert!(
                (with - without) / without < 1e-3,
                "{elevation}: {with} against {without}"
            );
            for view in [Vec3::Z, looking(5.0, 0.0), looking(5.0, 180.0)] {
                let with = luminance(sky_radiance(view, &lights, 0.0));
                let without = luminance(sky_radiance_with(tables, view, &lights, 0.0, Vec3::ZERO));
                assert!((with - without) / without < 1e-3, "{elevation} {view}");
            }
        }
    }

    #[test]
    fn a_clear_noon_lights_the_ground_as_on_earth() {
        let noon = horizontal_illuminance(&sun_at(90.0));
        assert!((90_000.0..130_000.0).contains(&noon), "{noon}");
        // The sky alone, without the sun, gives a tenth to a fifth of it.
        let direct = luminance(transmitted_illuminance(&sun_at(90.0).sun, 0.0));
        let sky_share = (noon - direct) / noon;
        assert!((0.08..0.25).contains(&sky_share), "{sky_share}");
    }
}
