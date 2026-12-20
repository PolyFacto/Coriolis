//! Leaving out small distant objects: an object that looks smaller than an
//! angle is not drawn, unless it is large enough to hide a character. The
//! rule is the same for every player, whatever the resolution: its values
//! are the server's.
//!
//! The graphics card applies the rule in its shaders, object by object,
//! each frame. It is written here too, in the same terms, so that it is
//! tested without a graphics card. A change to one side is a change to the
//! other.

use coriolis_core::content::Disappearance;
use coriolis_core::math::Vec3;

use crate::cascades::SMALL_CASTER_TEXELS;
use crate::culling::Placement;

/// The values of the rule, as the server sent them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vanishing {
    /// An object that looks smaller than this angle, in radians, its
    /// largest dimension seen from its nearest point, is not drawn. Zero
    /// leaves nothing out.
    pub smallest_angle: f32,
    /// An object at least this large, in metres, may hide a character and
    /// is kept, unless its settings allow it to go.
    pub cover_size: f32,
}

impl Vanishing {
    /// Whether an object of largest dimension `size`, in metres, which says
    /// `disappears`, may be left out at all.
    #[must_use]
    pub fn may_leave_out(&self, disappears: Disappearance, size: f32) -> bool {
        match disappears {
            Disappearance::Never => false,
            Disappearance::Allowed => true,
            Disappearance::Auto => size < self.cover_size,
        }
    }

    /// The tangent of the smallest angle: what a size divided by its
    /// distance is compared with.
    #[must_use]
    pub fn smallest_slope(&self) -> f32 {
        self.smallest_angle.tan()
    }

    /// Whether an object of largest dimension `size` that says
    /// `disappears`, seen from `distance` metres, is left out.
    #[must_use]
    pub fn leaves_out(&self, disappears: Disappearance, size: f32, distance: f32) -> bool {
        self.smallest_angle > 0.0
            && self.may_leave_out(disappears, size)
            && size < distance * self.smallest_slope()
    }

    /// Whether an object of largest dimension `size` that says
    /// `disappears` is left out of a shadow map whose texels measure
    /// `texel` metres, the same in the shaders of the shadows: it covers
    /// less than `cascades::SMALL_CASTER_TEXELS` of them, so that its shadow
    /// would not show, and it may be left out at all, as for the camera.
    /// What may hide a character always casts.
    #[must_use]
    pub fn leaves_out_of_shadow(&self, disappears: Disappearance, size: f32, texel: f32) -> bool {
        self.may_leave_out(disappears, size) && size < texel * SMALL_CASTER_TEXELS
    }
}

/// The largest dimension of a model whose box measures `size` along its
/// own axes, placed by `placement`: a scale along one axis stretches that
/// dimension only.
#[must_use]
pub fn placed_size(size: Vec3, placement: &Placement) -> f32 {
    let [x, y, z] = placement.axes().map(Vec3::length);
    (size * Vec3::new(x, y, z)).max_element()
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::Mat4;

    use super::*;

    /// The server's values as shipped.
    const SHIPPED: Vanishing = Vanishing {
        smallest_angle: 0.12 * std::f32::consts::PI / 180.0,
        cover_size: 0.5,
    };

    /// Where an object of `size` starts to be left out.
    fn limit(size: f32) -> f32 {
        size / SHIPPED.smallest_slope()
    }

    #[test]
    fn a_small_object_goes_beyond_the_angle_and_a_large_one_never() {
        // A can of 30 cm goes at about 140 m, a bottle of 10 cm at about 50.
        assert!((limit(0.3) - 143.2).abs() < 0.5, "{}", limit(0.3));
        assert!((limit(0.1) - 47.7).abs() < 0.5, "{}", limit(0.1));
        let can = |distance| SHIPPED.leaves_out(Disappearance::Auto, 0.3, distance);
        assert!(!can(140.0));
        assert!(can(145.0));
        // Half a metre may hide a prone player: it is kept at any distance.
        assert!(!SHIPPED.leaves_out(Disappearance::Auto, 0.5, 10_000.0));
        assert!(!SHIPPED.leaves_out(Disappearance::Auto, 3.0, 10_000.0));
    }

    #[test]
    fn the_settings_take_the_rule_over_both_ways() {
        assert!(!SHIPPED.leaves_out(Disappearance::Never, 0.1, 10_000.0));
        assert!(SHIPPED.leaves_out(Disappearance::Allowed, 3.0, 1.1 * limit(3.0)));
        assert!(!SHIPPED.leaves_out(Disappearance::Allowed, 3.0, 0.9 * limit(3.0)));
        // An angle of zero leaves nothing out.
        let none = Vanishing {
            smallest_angle: 0.0,
            ..SHIPPED
        };
        assert!(!none.leaves_out(Disappearance::Allowed, 0.01, 10_000.0));
    }

    #[test]
    fn only_what_may_go_and_covers_less_than_a_texel_casts_no_shadow() {
        // A texel of 10 cm, as in the last fine cascade, of half a metre,
        // as in the far one.
        for texel in [0.1, 0.5] {
            let left_out = |disappears, size| SHIPPED.leaves_out_of_shadow(disappears, size, texel);
            // A pebble covers less than a texel.
            assert!(left_out(Disappearance::Auto, 0.09));
            // What may hide a character, or must stay, always casts.
            assert!(!left_out(Disappearance::Auto, SHIPPED.cover_size));
            assert!(!left_out(Disappearance::Auto, 3.0));
            assert!(!left_out(Disappearance::Never, 0.01));
            // What covers a texel casts.
            assert!(!left_out(Disappearance::Allowed, texel * 1.01));
            assert!(left_out(Disappearance::Allowed, texel * 0.99));
        }
        // A building, a wall, a hedge, a car: kept in the far cascade, even
        // when allowed to go for the camera when it looks small.
        for size in [2.0, 4.0, 20.0] {
            assert!(!SHIPPED.leaves_out_of_shadow(Disappearance::Allowed, size, 0.5));
        }
    }

    #[test]
    fn the_size_follows_the_scale_of_the_placement() {
        let size = Vec3::new(0.3, 0.05, 0.7);
        let plain = Placement::new(Mat4::IDENTITY);
        assert!((placed_size(size, &plain) - 0.7).abs() < 1e-6);
        let tenth = Placement::new(Mat4::from_scale(Vec3::splat(0.1)));
        assert!((placed_size(size, &tenth) - 0.07).abs() < 1e-6);
        // Stretched along X only: the dimension along X grows past the
        // others.
        let stretched = Placement::new(Mat4::from_scale(Vec3::new(4.0, 1.0, 1.0)));
        assert!((placed_size(size, &stretched) - 1.2).abs() < 1e-6);
        // Turned, the dimensions stay those of the model.
        let turned = Placement::new(Mat4::from_rotation_z(1.0));
        assert!((placed_size(size, &turned) - 0.7).abs() < 1e-5);
    }
}
