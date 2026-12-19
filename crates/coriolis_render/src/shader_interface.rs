// What the Rust code and the shaders share: constants and the layout of the
// data they exchange. This file is the only definition of both. The crate
// turns it into Rust constants and structures (see `interface.rs`); the
// build script turns it into the Slang file the shaders include.
//
// A structure only holds `uint`, `float4`, `float4x4` and arrays of
// `float4`, ordered so that no padding is needed; the build script checks
// it.

shader_interface! {
    constants {
        /// Most vertices of a cluster.
        MAX_CLUSTER_VERTICES = 64;
        /// Most triangles of a cluster.
        MAX_CLUSTER_TRIANGLES = 124;
        /// Most clusters one run names: what one task shader judges and
        /// hands to the mesh shaders.
        CLUSTERS_PER_RUN = 32;
        /// Number of planes that bound what the camera sees: left, right,
        /// bottom, top and near. The far plane is at infinity.
        FRUSTUM_PLANE_COUNT = 5;

        /// Number of halvings between the depth buffer and the first level
        /// of the pyramid of depths: that level is half its size.
        PYRAMID_BASE_SHIFT = 1;
        /// Number of pixels added on each side of the rectangle a ball
        /// covers on screen, against rounding.
        RECTANGLE_MARGIN = 1;

        /// View mode: the scene as it is.
        VIEW_NORMAL = 0;
        /// View mode: each cluster in a colour of its own.
        VIEW_CLUSTERS = 1;
        /// View mode: each instance in a colour of its own.
        VIEW_OBJECTS = 2;
        /// View mode: each instance in the colour of the level of detail
        /// it is drawn at.
        VIEW_LODS = 3;

        /// Most levels of detail a mesh has, the full mesh included.
        MAX_DETAIL_LEVELS = 8;
        /// What the level of detail an instance showed is when it is not
        /// known yet: in a new scene, every level is judged on the
        /// threshold alone. Also what the level an instance fades from is
        /// when it is not fading.
        LEVEL_UNKNOWN = 255;
        /// Number of bits the level an instance fades from is shifted by
        /// in the word that keeps its levels.
        LEVEL_LEAVING_SHIFT = 8;
        /// The bits of one level in that word.
        LEVEL_MASK = 255;
        /// Number of words of what an instance showed: its levels, then
        /// when its fade started, in seconds, as the bits of a float.
        LEVEL_STATE_WORDS = 2;
        /// Number of bits the level of detail of a run is shifted by in its
        /// flags.
        RUN_LEVEL_SHIFT = 8;

        /// Flag of an instance stretched more along one of its axes than
        /// along another: its clusters are not judged on the way they face.
        INSTANCE_IS_STRETCHED = 1;
        /// Flag of an instance that cross-fades between two levels of
        /// detail; without it, it changes level at once.
        INSTANCE_FADES = 2;
        /// Flag of an instance never left out for looking small.
        INSTANCE_NEVER_VANISHES = 4;
        /// Flag of an instance that may be left out for looking small even
        /// when it is large enough to hide a character.
        INSTANCE_MAY_VANISH = 8;
        /// Flag of the first run of a level of detail of an instance.
        RUN_STARTS_INSTANCE = 1;

        /// Flag of a draw call of the early pass: it draws what is
        /// remembered as visible and judges nothing on what hides it.
        DRAW_IS_EARLY = 1;
        /// Flag of a draw call whose batch remembers, run by run, which
        /// clusters were visible in the previous frame.
        DRAW_REMEMBERS = 2;

        /// Number of pixels along each side of the square of the pattern
        /// of a fade.
        DITHER_SIDE = 4;

        /// Counter of the instances left after culling.
        COUNTER_OBJECTS_LEFT = 0;
        /// Counter of the clusters culled because out of view.
        COUNTER_CLUSTERS_OUT_OF_VIEW = 1;
        /// Counter of the clusters culled because facing away.
        COUNTER_CLUSTERS_FACING_AWAY = 2;
        /// Counter of the clusters drawn.
        COUNTER_CLUSTERS_DRAWN = 3;
        /// Counter of the triangles of the clusters drawn.
        COUNTER_TRIANGLES_DRAWN = 4;
        /// Counter of the clusters culled because hidden behind something.
        COUNTER_CLUSTERS_HIDDEN = 5;
        /// First of the counters of the instances left after culling, one
        /// per level of detail they are drawn at.
        COUNTER_OBJECTS_AT_LEVEL = 6;
        /// Counter of the instances left after culling that fade between
        /// two levels of detail.
        COUNTER_OBJECTS_FADING = 14;
        /// Counter of the instances in view left out for looking small.
        COUNTER_OBJECTS_VANISHED = 15;
        /// Number of counters.
        COUNTER_COUNT = 16;

        /// Descriptor set of what belongs to one frame.
        FRAME_SET = 0;
        /// Binding of the values of the frame.
        FRAME_UNIFORMS_BINDING = 0;
        /// Binding of the counters the shaders add to.
        COUNTERS_BINDING = 1;
        /// Binding of the pyramid of depths.
        PYRAMID_BINDING = 2;

        /// Descriptor set of the geometry of every mesh, and the textures.
        GEOMETRY_SET = 1;
        /// Binding of the vertices of every mesh.
        VERTICES_BINDING = 0;
        /// Binding of the vertices of each cluster, as places among the
        /// vertices of every mesh.
        CLUSTER_VERTICES_BINDING = 1;
        /// Binding of the triangles of each cluster, three corners packed
        /// in one word.
        CLUSTER_TRIANGLES_BINDING = 2;
        /// Binding of the clusters.
        CLUSTERS_BINDING = 3;
        /// Binding of the textures.
        TEXTURES_BINDING = 4;

        /// Descriptor set of a batch of instances.
        BATCH_SET = 2;
        /// Binding of the instances of the batch.
        INSTANCES_BINDING = 0;
        /// Binding of the runs of clusters of the batch.
        RUNS_BINDING = 1;
        /// Binding of what the batch remembers: one word per run, one bit
        /// per cluster of the run, set when the cluster was visible.
        VISIBILITY_BINDING = 2;
        /// Binding of the level of detail each instance of the batch
        /// showed and the fade it was in: two states per instance, of
        /// `LEVEL_STATE_WORDS` each, one read by a frame and the other
        /// written for the next, in turn.
        LEVELS_BINDING = 3;

        /// Binding of the level a level of the pyramid is built from.
        PYRAMID_SOURCE_BINDING = 0;
        /// Binding of the level being built.
        PYRAMID_TARGET_BINDING = 1;
        /// Number of texels along each side of the square one group of the
        /// shader that builds the pyramid writes.
        PYRAMID_GROUP_SIDE = 8;
    }

    /// Values shared by everything drawn in a frame.
    struct FrameUniforms {
        /// Takes a position relative to the camera to clip space.
        clip_from_camera_relative: float4x4,
        /// Where the camera is in the world.
        camera_position: float4,
        /// Where the viewpoint that culling judges from is in the world:
        /// the camera, unless the culling is frozen.
        culling_position: float4,
        /// The planes that bound what that viewpoint sees, relative to it:
        /// a point is inside when its dot product with the first three
        /// values, plus the fourth, is positive.
        frustum_planes: [float4; 5],
        /// Unit vector towards the right of the screen of that viewpoint,
        /// then what a distance to the right divided by the distance ahead
        /// is multiplied by to give a normalised screen coordinate.
        screen_right: float4,
        /// The same towards the bottom of the screen.
        screen_down: float4,
        /// Unit vector that viewpoint looks along, then the distance of
        /// its near plane.
        view_forward: float4,
        /// Unit vector from any surface towards the sun.
        direction_to_sun: float4,
        /// Light received by a surface that faces the sun.
        sun_radiance: float4,
        /// Light received by every surface, whatever its orientation.
        ambient_radiance: float4,
        /// What the error of a level, in metres, is multiplied by to be
        /// compared with the distance it is seen from, for the viewpoint
        /// culling judges from: a level fits when the product is no larger.
        /// Then what that product is multiplied by for a level lighter than
        /// the one the instance showed, which must fit by a margin. Then
        /// the time a fade between two levels lasts, in seconds, zero to
        /// change at once. Then the time of the frame, in seconds, from
        /// the creation of the renderer.
        level_choice: float4,
        /// What leaves out an instance that looks small: the tangent of the
        /// smallest angle it may look, zero to leave nothing out, then the
        /// size in metres from which it may hide a character and is kept.
        /// The last two are unused.
        vanishing: float4,
        /// One of the view modes.
        view_mode: uint,
        /// Whether the shaders add to the counters; zero when they do not.
        counts_culling: uint,
        /// Width of the depth buffer the pyramid of depths was built from.
        depth_width: uint,
        /// Height of that depth buffer.
        depth_height: uint,
        /// Number of levels of the pyramid of depths.
        pyramid_level_count: uint,
        /// Which of its two words for each instance a frame reads the level
        /// it showed from: 0 or 1. It writes the other.
        level_parity: uint,
        /// Whether the levels of detail are chosen anew; zero while the
        /// culling is frozen, when each instance keeps the level it showed.
        chooses_levels: uint,
        /// Unused.
        padding_0: uint,
    }

    /// One vertex of a mesh.
    struct VertexRecord {
        /// Position in the mesh's own space, then the first texture
        /// coordinate.
        position_u: float4,
        /// Unit vector out of the surface, then the second texture
        /// coordinate.
        normal_v: float4,
    }

    /// One cluster of a mesh.
    struct ClusterRecord {
        /// Centre, then radius, of a ball that contains it, in the mesh's
        /// own space.
        bounds: float4,
        /// Tip of the cone of the directions it is seen from behind from,
        /// then the cosine of the angle of that cone.
        cone_apex_cutoff: float4,
        /// Unit vector along that cone.
        cone_axis: float4,
        /// Where its vertices start among the vertices of the clusters.
        first_vertex: uint,
        /// Number of its vertices.
        vertex_count: uint,
        /// Where its triangles start among the triangles of the clusters.
        first_triangle: uint,
        /// Number of its triangles.
        triangle_count: uint,
    }

    /// One mesh placed in the world.
    struct InstanceRecord {
        /// Where the mesh's own X axis points in the world, scaled.
        world_x_axis: float4,
        /// Where the mesh's own Y axis points in the world, scaled.
        world_y_axis: float4,
        /// Where the mesh's own Z axis points in the world, scaled.
        world_z_axis: float4,
        /// Where the mesh's origin is in the world, then the largest of
        /// the scales along the three axes.
        translation_scale: float4,
        /// Linear colour multiplied with the texture.
        tint: float4,
        /// Centre, then radius, of a ball that contains the mesh, in the
        /// mesh's own space.
        bounds: float4,
        /// Centre, then radius, of a ball that contains the whole model the
        /// mesh is a part of, in its own space: every part chooses its level
        /// of detail from it, so that they all change together.
        level_bounds: float4,
        /// For each level of detail of the model, a bound of the distance
        /// between its surface and the full model, in metres, scaled as the
        /// instance is and multiplied by its `detail`.
        level_errors: [float4; 2],
        /// The largest dimension of the whole model the mesh is a part of,
        /// in metres, scaled as the instance is. The last three are unused.
        model_size: float4,
        /// Place of its texture among the textures.
        texture: uint,
        /// Flags of the instance.
        flags: uint,
        /// Number of levels of detail of the model the instance may show.
        level_count: uint,
        /// Number of levels of the mesh: a part with fewer levels than its
        /// model stays on its last.
        mesh_level_count: uint,
    }

    /// Up to `CLUSTERS_PER_RUN` clusters in a row of one level of detail of
    /// one instance.
    struct RunRecord {
        /// Place of the instance in its batch.
        instance: uint,
        /// Place of the first cluster among the clusters.
        first_cluster: uint,
        /// Number of clusters.
        cluster_count: uint,
        /// Flags of the run, then its level of detail, shifted by
        /// `RUN_LEVEL_SHIFT`.
        flags: uint,
    }

    /// Values that change with each draw call.
    struct DrawConstants {
        /// Place in its batch of the first run the call draws.
        first_run: uint,
        /// What tells the instances of this batch from those of the others
        /// when each is given a colour of its own.
        color_offset: uint,
        /// Flags of the call.
        flags: uint,
    }

    /// Values of the building of one level of the pyramid of depths.
    struct PyramidConstants {
        /// Width of the level it is built from.
        source_width: uint,
        /// Height of that level.
        source_height: uint,
    }
}
