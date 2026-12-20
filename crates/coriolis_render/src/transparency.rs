//! What is seen through, glass, is drawn after the lighting pass, over the
//! lit picture of what is behind it. Blending one pane over another only
//! comes out right drawn from the farthest to the nearest, and the graphics
//! card keeps no order between the clusters of one draw call: each object
//! seen through is drawn by a draw call of its own, the objects sorted
//! every frame by the distance from the camera to their centre. Two panes
//! of one object can still come in the wrong order, as in Unreal.

use coriolis_core::math::Vec3;

/// The runs of one instance seen through, in the table of its batch, after
/// those of every opaque instance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TransparentRuns {
    /// Place of its first run in the table of its batch.
    pub(crate) first_run: u32,
    /// Number of its runs, every level of detail included.
    pub(crate) run_count: u32,
    /// Centre of the ball that contains its mesh, in the world.
    pub(crate) centre: Vec3,
}

/// `items` from the farthest from `camera` to the nearest, each placed by
/// the centre beside it; items at the same distance keep their order.
pub(crate) fn farthest_first<T>(
    items: impl IntoIterator<Item = (T, Vec3)>,
    camera: Vec3,
) -> Vec<T> {
    let mut placed: Vec<(T, f32)> = items
        .into_iter()
        .map(|(item, centre)| (item, centre.distance_squared(camera)))
        .collect();
    placed.sort_by(|(_, a), (_, b)| b.total_cmp(a));
    placed.into_iter().map(|(item, _)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_seen_through_is_drawn_from_the_farthest_to_the_nearest() {
        let panes = [
            ("near", Vec3::new(0.0, 2.0, 0.0)),
            ("far", Vec3::new(0.0, 30.0, 0.0)),
            ("middle", Vec3::new(5.0, 10.0, 0.0)),
        ];
        assert_eq!(farthest_first(panes, Vec3::ZERO), ["far", "middle", "near"]);
        // From the other side, the other way round.
        assert_eq!(
            farthest_first(panes, Vec3::new(0.0, 40.0, 0.0)),
            ["near", "middle", "far"]
        );
    }

    #[test]
    fn panes_as_far_keep_the_order_of_their_tables() {
        let panes = [
            ("first", Vec3::new(1.0, 0.0, 0.0)),
            ("second", Vec3::new(0.0, 1.0, 0.0)),
            ("third", Vec3::new(0.0, 0.0, 1.0)),
        ];
        assert_eq!(
            farthest_first(panes, Vec3::ZERO),
            ["first", "second", "third"]
        );
        assert!(farthest_first::<u32>([], Vec3::ZERO).is_empty());
    }
}
