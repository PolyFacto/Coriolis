// The second-order spherical harmonics in a unit direction without their
// factors, in the order of `shading::harmonic_polynomials`: 1, y, z, x,
// xy, yz, 3z^2 - 1, xz and x^2 - y^2. Shared by the passes that light
// surfaces from the sky and by the pass that sums the sky into them.

// What multiplies z^2 in the zonal harmonic of the second band, 3z^2 - 1.
static const float ZONAL_HARMONIC_SLOPE = 3.0;

// The polynomials of the harmonics at unit `n`.
void harmonic_polynomials(float3 n, out float values[SKY_IRRADIANCE_COEFFICIENTS])
{
    values = {
        1.0, n.y, n.z, n.x, n.x * n.y, n.y * n.z, ZONAL_HARMONIC_SLOPE * n.z * n.z - 1.0, n.x * n.z,
        n.x * n.x - n.y * n.y
    };
}
