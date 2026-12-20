// The atmosphere of the Earth, Hillaire's model, as `atmosphere.rs`, where
// it is tested: the air at an altitude, the phase functions, rays against
// the spheres of the ground and of the top of the atmosphere, the places of
// the tables, and how the passes that light the picture read the sky and
// the haze. The file that includes this one declares `frame`, the values
// of the frame, which hold the atmosphere and its two lights.
//
// Distances are in kilometres, with the centre of the Earth at the origin
// and the camera straight above it; directions are in the axes of the
// world, Z up.

static const float ATMOSPHERE_PI = 3.14159265358979;

// A whole turn, in radians.
static const float FULL_TURN = 6.28318530717959;

// The solid angle of the whole sphere, 4 pi.
static const float SPHERE_SOLID_ANGLE = 12.5663706143592;

// Rayleigh's phase function without its angular term: 3 / (16 pi).
static const float RAYLEIGH_PHASE = 0.0596831036594608;

// The Cornette-Shanks phase function without its angular terms: 3 / (8 pi).
static const float MIE_PHASE = 0.119366207318922;

// Exponent of the last term of the Cornette-Shanks phase function.
static const float MIE_PHASE_EXPONENT = 1.5;

// The phase function of a medium that scatters evenly: 1 / (4 pi).
static const float ISOTROPIC_PHASE = 0.0795774715459477;

// Smallest extinction a step divides by.
static const float MIN_EXTINCTION = 1e-9;

// Position of a sample within its step, or of a texel's centre within the
// texel: the middle.
static const float STEP_MIDDLE = 0.5;

// Lowest a point the model starts a ray from stands above the ground, in
// kilometres, as `atmosphere::MIN_CAMERA_ALTITUDE_KM`: a ray from the
// ground itself would meet it at once.
static const float MIN_ALTITUDE = 0.001;

// What a ray that misses a sphere returns.
static const float NO_HIT = -1.0;

// Metres in a kilometre.
static const float METRES_PER_KM = 1000.0;

// Depth of the near plane, where reversed depth is largest.
static const float NEAR_DEPTH = 1.0;

// The brightest a light written to the scene colour may be, once
// pre-exposed: below the largest half float, so that the sun's disc never
// becomes infinite.
static const float BRIGHTEST_SCENE_COLOUR = 60000.0;

// What the air holds at one altitude.
struct Medium
{
    // Light scattered per kilometre, Rayleigh and Mie together.
    float3 scattering;
    // Of it, Rayleigh's.
    float3 rayleigh;
    // Of it, Mie's.
    float mie;
    // Light lost per kilometre, scattered or absorbed.
    float3 extinction;
};

float bottom_radius()
{
    return frame.atmosphere_planet.x;
}

float top_radius()
{
    return frame.atmosphere_planet.y;
}

// Distance of the camera from the centre of the Earth.
float camera_height()
{
    return frame.atmosphere_planet.x + frame.atmosphere_planet.z;
}

// The air at `altitude` above the ground.
Medium medium_at(float altitude)
{
    float height = max(altitude, 0.0);
    float4 rayleigh = frame.atmosphere_rayleigh;
    float4 mie = frame.atmosphere_mie;
    float4 ozone = frame.atmosphere_ozone;
    float3 rayleigh_scattering = rayleigh.rgb * exp(-height / rayleigh.w);
    float mie_density = exp(-height / mie.z);
    float ozone_density = max(1.0 - abs(height - ozone.w) / frame.atmosphere_layers.x, 0.0);
    Medium medium;
    medium.rayleigh = rayleigh_scattering;
    medium.mie = mie.x * mie_density;
    medium.scattering = rayleigh_scattering + medium.mie;
    medium.extinction = rayleigh_scattering + (mie.x + mie.y) * mie_density + ozone.rgb * ozone_density;
    return medium;
}

// Distance along unit `direction` from `origin` to the sphere of
// `radius` around the centre of the Earth, the nearest ahead, or NO_HIT.
float ray_sphere(float3 origin, float3 direction, float radius)
{
    float b = dot(origin, direction);
    float c = dot(origin, origin) - radius * radius;
    float discriminant = b * b - c;
    if (discriminant < 0.0)
    {
        return NO_HIT;
    }
    float root = sqrt(discriminant);
    float near = -b - root;
    float far = -b + root;
    return near >= 0.0 ? near : (far >= 0.0 ? far : NO_HIT);
}

// Whether the ground hides the light along unit `direction` from `point`,
// on the ground or above it: whether the light is below the horizon of the
// point, as `atmosphere::is_shadowed_by_the_ground`.
bool is_shadowed_by_the_ground(float3 point, float3 direction)
{
    float radius = length(point);
    float below_ground = bottom_radius() / radius;
    float horizon = -sqrt(max(1.0 - below_ground * below_ground, 0.0));
    return dot(point, direction) / radius < horizon;
}

// How far a ray from `origin` along unit `direction` goes through the air:
// to the ground when it meets it, which `meets_ground` says, else to the
// top.
float march_length(float3 origin, float3 direction, out bool meets_ground)
{
    float ground = ray_sphere(origin, direction, bottom_radius());
    meets_ground = ground >= 0.0;
    return meets_ground ? ground : max(ray_sphere(origin, direction, top_radius()), 0.0);
}

// The length of the horizontal path from the ground to the top.
float horizon_path()
{
    return sqrt(top_radius() * top_radius() - bottom_radius() * bottom_radius());
}

// Bruneton's coordinates in the table of transmittance, as
// `atmosphere::transmittance_uv`.
float2 transmittance_uv(float radius, float cos_zenith)
{
    float horizon = horizon_path();
    float rho = sqrt(max(radius * radius - bottom_radius() * bottom_radius(), 0.0));
    float discriminant = radius * radius * (cos_zenith * cos_zenith - 1.0) + top_radius() * top_radius();
    float distance = max(-radius * cos_zenith + sqrt(max(discriminant, 0.0)), 0.0);
    float shortest = top_radius() - radius;
    float longest = rho + horizon;
    return float2((distance - shortest) / (longest - shortest), rho / horizon);
}

// The radius and cosine of zenith `transmittance_uv` gives `uv`, as
// `atmosphere::transmittance_parameters`.
void transmittance_parameters(float2 uv, out float radius, out float cos_zenith)
{
    float horizon = horizon_path();
    float rho = horizon * uv.y;
    radius = sqrt(rho * rho + bottom_radius() * bottom_radius());
    float shortest = top_radius() - radius;
    float longest = rho + horizon;
    float distance = shortest + uv.x * (longest - shortest);
    cos_zenith = distance <= 0.0
        ? 1.0
        : clamp((horizon * horizon - rho * rho - distance * distance) / (2.0 * radius * distance), -1.0, 1.0);
}

// The unit direction in the plane of X and Z whose cosine with Z is
// `cos_zenith`, towards X.
float3 direction_at_zenith_cosine(float cos_zenith)
{
    return float3(sqrt(max(1.0 - cos_zenith * cos_zenith, 0.0)), 0.0, cos_zenith);
}

// The angle between the zenith and the horizon seen from `view_height`,
// then the angle between the horizon and the nadir.
float2 horizon_angles(float view_height)
{
    float horizon = sqrt(max(view_height * view_height - bottom_radius() * bottom_radius(), 0.0));
    float beta = acos(clamp(horizon / view_height, -1.0, 1.0));
    return float2(ATMOSPHERE_PI - beta, beta);
}

// Where the table of the sky seen from `view_height` holds unit `view`, as
// shares of the way, as `atmosphere::sky_view_unit`.
float2 sky_view_unit(float3 view, float view_height)
{
    float2 angles = horizon_angles(view_height);
    float zenith = acos(clamp(view.z, -1.0, 1.0));
    float down = zenith < angles.x
        ? (1.0 - sqrt(max(1.0 - zenith / angles.x, 0.0))) * STEP_MIDDLE
        : sqrt(max((zenith - angles.x) / angles.y, 0.0)) * STEP_MIDDLE + STEP_MIDDLE;
    float azimuth = atan2(view.y, view.x);
    azimuth = (azimuth < 0.0 ? azimuth + FULL_TURN : azimuth) / FULL_TURN;
    return float2(azimuth, min(down, 1.0));
}

// The unit direction `sky_view_unit` gives `unit`, as
// `atmosphere::sky_view_direction`.
float3 sky_view_direction(float2 unit, float view_height)
{
    float2 angles = horizon_angles(view_height);
    float zenith;
    if (unit.y < STEP_MIDDLE)
    {
        float coordinate = 1.0 - unit.y / STEP_MIDDLE;
        zenith = angles.x * (1.0 - coordinate * coordinate);
    }
    else
    {
        float coordinate = unit.y / STEP_MIDDLE - 1.0;
        zenith = angles.x + angles.y * coordinate * coordinate;
    }
    float azimuth = FULL_TURN * unit.x;
    return float3(sin(zenith) * cos(azimuth), sin(zenith) * sin(azimuth), cos(zenith));
}

// The texture coordinate of the texel centre that stands for `unit` of the
// way along a side of `size` texels, as `atmosphere::texel_centred`.
float2 texel_centred(float2 unit, float2 size)
{
    return (unit * (size - 1.0) + STEP_MIDDLE) / size;
}

// The share of the way `coordinate` stands for, as
// `atmosphere::unit_from_texel`.
float2 unit_from_texel(float2 coordinate, float2 size)
{
    return (coordinate * size - STEP_MIDDLE) / (size - 1.0);
}

// Rayleigh's phase function at the cosine of the angle of scattering.
float rayleigh_phase(float cosine)
{
    return RAYLEIGH_PHASE * (1.0 + cosine * cosine);
}

// The Cornette-Shanks phase function of the haze.
float mie_phase(float cosine)
{
    float g = frame.atmosphere_mie.w;
    float g2 = g * g;
    return MIE_PHASE * (1.0 - g2) * (1.0 + cosine * cosine)
        / ((2.0 + g2) * pow(1.0 + g2 - 2.0 * g * cosine, MIE_PHASE_EXPONENT));
}

// The unit direction the camera looks along through a point of the screen,
// in normalised coordinates.
float3 view_direction(float2 ndc)
{
    float4 point = mul(frame.camera_relative_from_clip, float4(ndc, NEAR_DEPTH, 1.0));
    return normalize(point.xyz / point.w);
}

// The sky seen from the camera along unit `view`, pre-exposed, from its
// table.
float3 sky_view_radiance(Sampler2D<float4> table, float3 view)
{
    float2 unit = sky_view_unit(view, camera_height());
    return table.SampleLevel(texel_centred(unit, float2(SKY_VIEW_WIDTH, SKY_VIEW_HEIGHT)), 0.0).rgb;
}

// What shows of the sun's disc along unit `view`, pre-exposed: its light
// at the camera spread over its disc.
float3 sun_disc(float3 view)
{
    float cos_radius = frame.atmosphere_layers.y;
    if (dot(view, frame.direction_to_sun.xyz) < cos_radius)
    {
        return float3(0.0);
    }
    float disc_solid_angle = FULL_TURN * (1.0 - cos_radius);
    float3 radiance = frame.sun_illuminance.rgb / disc_solid_angle * frame.pre_exposure;
    return min(radiance, BRIGHTEST_SCENE_COLOUR);
}

// What shows of the moon's disc along unit `view`, pre-exposed, as
// `celestial.rs` describes it: a sphere seen from the Earth, lit by the sun
// as a Lambert surface whose albedo `moon_map` gives, an equirectangular
// map centred on the middle of the near side, north up. Its light crosses
// the air as the moon's light on the scene does.
float3 moon_disc(float3 view, Sampler2D<float4> moon_map)
{
    float3 centre = frame.direction_to_moon.xyz;
    float along = dot(view, centre);
    if (along < frame.celestial.x)
    {
        return float3(0.0);
    }
    // The moon as a sphere at a distance of one, the ray from the eye
    // meeting it on the side that faces the Earth.
    float radius = frame.celestial.y;
    float3 off_axis = view * along - centre;
    float closest = dot(off_axis, off_axis);
    if (closest >= radius * radius)
    {
        return float3(0.0);
    }
    float3 normal = (off_axis - view * sqrt(radius * radius - closest)) / radius;
    float3 towards_earth = -centre;
    float3 north = normalize(frame.moon_surface.xyz - towards_earth * dot(frame.moon_surface.xyz, towards_earth));
    // Seen from the Earth with the moon's north up, its east is on the
    // right.
    float3 east = cross(centre, north);
    float longitude = atan2(dot(normal, east), dot(normal, towards_earth));
    float latitude = asin(clamp(dot(normal, north), -1.0, 1.0));
    float2 place = float2(STEP_MIDDLE + longitude / FULL_TURN, STEP_MIDDLE - latitude / ATMOSPHERE_PI);
    // As many texels of the map along a pixel as a pixel spans of the
    // moon's surface near the middle of its disc.
    float width;
    float height;
    moon_map.GetDimensions(width, height);
    float texels_per_pixel = width / FULL_TURN * frame.celestial.w / radius;
    float3 albedo = moon_map.SampleLevel(place, log2(max(texels_per_pixel, 1.0))).rgb * frame.moon_surface.w;
    float3 through_air = frame.moon_illuminance.rgb / max(frame.direction_to_moon.w, MIN_EXTINCTION);
    float lit = max(dot(normal, frame.direction_to_sun.xyz), 0.0);
    float3 radiance = through_air * albedo * frame.direction_to_sun.w * lit / ATMOSPHERE_PI;
    return min(radiance * frame.pre_exposure, BRIGHTEST_SCENE_COLOUR);
}

// What shows of the sun's and the moon's discs along unit `view`,
// pre-exposed, behind the sky's own light. The stars are points the stars'
// pass adds.
float3 celestial_bodies(float3 view, Sampler2D<float4> moon_map)
{
    return sun_disc(view) + moon_disc(view, moon_map);
}

// The light of a star giving `illuminance` lux above the atmosphere, seen
// from the camera along unit `view` through the air, whose transmittance
// `table` holds, spread over one pixel, pre-exposed. Nothing below the
// horizon.
float3 star_light(float3 view, float3 illuminance, Sampler2D<float4> table)
{
    float3 camera = float3(0.0, 0.0, camera_height());
    if (is_shadowed_by_the_ground(camera, view))
    {
        return float3(0.0);
    }
    float3 through_air = table.SampleLevel(transmittance_uv(camera_height(), view.z), 0.0).rgb;
    return min(illuminance * through_air * frame.celestial.z * frame.pre_exposure, BRIGHTEST_SCENE_COLOUR);
}

// The haze between the camera and what it sees at `distance` metres
// through the point of the screen at `screen_share` (0 to 1 from the top
// left): the light it adds, pre-exposed, and what it lets through. Nearer
// than the first slice of its volume, it fades in from nothing.
float4 aerial_perspective_at(Sampler3D<float4> volume, float2 screen_share, float distance)
{
    float depth = sqrt(saturate(distance / METRES_PER_KM / frame.atmosphere_layers.z));
    float4 haze = volume.SampleLevel(float3(screen_share, depth), 0.0);
    float first_slice = STEP_MIDDLE / AERIAL_PERSPECTIVE_SIZE;
    float weight = saturate(depth / first_slice);
    return float4(haze.rgb * weight, lerp(1.0, haze.a, weight));
}
