// What the Rust code and the shaders share: constants and the layout of the
// data they exchange. This file is the only definition of both. The crate
// turns it into Rust constants and structures (see `interface.rs`); the
// build script turns it into the Slang file the shaders include.
//
// A structure only holds `uint`, `float`, `float4`, `float4x4` and arrays
// of `float4`, ordered so that no padding is needed; the build script checks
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

        /// View mode: the scene as it is, lit.
        VIEW_LIT = 0;
        /// View mode: each cluster in a colour of its own, lit.
        VIEW_CLUSTERS = 1;
        /// View mode: each instance in a colour of its own, lit.
        VIEW_OBJECTS = 2;
        /// View mode: each instance in the colour of the level of detail
        /// it is drawn at, lit.
        VIEW_LODS = 3;
        /// View mode: the base colour of each surface, without light.
        VIEW_BASE_COLOUR = 4;
        /// View mode: the normal of each surface in the axes of the world,
        /// as the G-buffer stores it.
        VIEW_WORLD_NORMAL = 5;
        /// View mode: the roughness of each surface, in grey.
        VIEW_ROUGHNESS = 6;
        /// View mode: the metal of each surface, in grey.
        VIEW_METAL = 7;
        /// View mode: the ambient occlusion of each surface, in grey.
        VIEW_OCCLUSION = 8;
        /// View mode: the light each surface emits, alone.
        VIEW_EMISSIVE = 9;
        /// View mode: the light alone, every surface a neutral grey.
        VIEW_LIGHTING_ONLY = 10;
        /// View mode: base colour and emissive light, without light.
        VIEW_UNLIT = 11;
        /// View mode: how many texels of its base colour map each surface
        /// shows per metre, against a target.
        VIEW_TEXEL_DENSITY = 12;
        /// View mode: the share of each layer of a layered material, the
        /// first in red, the second in green, the third in blue, height
        /// included; every other surface grey; lit.
        VIEW_LAYERS = 13;
        /// View mode: how many times each pixel was drawn, as Unreal's
        /// Quad Overdraw: what draws a pixel over and over, as leaves or
        /// panes one behind the other, shows hot.
        VIEW_OVERDRAW = 14;
        /// View mode: how much of the sky each surface sees, in grey: white
        /// where it sees the whole sky, black where it sees none, as Unreal's
        /// Ambient Occlusion visualisation.
        VIEW_SKY_OCCLUSION = 15;
        /// View mode: the scene lit, each pixel tinted by the cascade of
        /// the shadows of the sun and the moon it reads, as Unreal's Shadow
        /// Cascades visualisation.
        VIEW_SHADOW_CASCADES = 16;
        /// View mode: how many point and spot lights reach each pixel, as
        /// Unreal's Light Complexity: black for none, then up its ramp of
        /// colours to near white for many.
        VIEW_LIGHT_COMPLEXITY = 17;
        /// View mode: how each pixel moved since the previous frame, as
        /// Unreal's velocity visualisation: black where it stands still, a
        /// colour per direction, brighter the farther it moved.
        VIEW_MOTION_VECTORS = 18;
        /// View mode: the light the probes of indirect light give alone, on
        /// a white surface, as Unreal's Lumen Global Illumination view.
        VIEW_INDIRECT_LIGHT = 19;
        /// View mode: what each surface reflects from around it alone, of
        /// the sky and of what the probes of indirect light see, before the
        /// surface dims or tints it, as Unreal's Reflections view.
        VIEW_REFLECTIONS = 20;

        /// Most textures that can exist at once, the missing-texture
        /// pattern included.
        MAX_TEXTURES = 1024;
        /// Place of a map a material does not have: the first place beyond
        /// the table of textures.
        NO_TEXTURE = 1024;
        /// Most materials one frame draws with: those of the scene and
        /// those of what moves together.
        MAX_MATERIALS = 4096;
        /// Flag of a material drawn from both sides.
        MATERIAL_TWO_SIDED = 1;
        /// Flag of a material whose pixels are discarded where the alpha of
        /// its base colour is below its threshold.
        MATERIAL_CUTOUT = 2;
        /// Flag of a material whose normal map follows the DirectX
        /// convention: its green channel is turned around.
        MATERIAL_FLIP_GREEN = 4;
        /// Flag of a material that reads its base colour map through the
        /// second texture coordinates.
        MATERIAL_BASE_COLOUR_UV1 = 8;
        /// The same for its normal map.
        MATERIAL_NORMAL_UV1 = 16;
        /// The same for its occlusion map.
        MATERIAL_OCCLUSION_UV1 = 32;
        /// The same for its roughness and metal map.
        MATERIAL_ROUGHNESS_METAL_UV1 = 64;
        /// The same for its emissive map.
        MATERIAL_EMISSIVE_UV1 = 128;
        /// The same for its height map.
        MATERIAL_HEIGHT_UV1 = 256;
        /// Flag of a layered material: the `LAYER_COUNT` materials that
        /// follow it in the table are its layers, mixed by the colour painted
        /// on the vertices.
        MATERIAL_LAYERED = 512;
        /// Flag of a material lit through from behind, Unreal's Two Sided
        /// Foliage: its subsurface colour shows where the light is behind
        /// it.
        MATERIAL_FOLIAGE = 1024;
        /// Flag of a material seen through: glass, drawn after the lighting
        /// pass over what is behind it.
        MATERIAL_GLASS = 2048;
        /// Flag of a material whose subsurface colour, or whose glass tint,
        /// is multiplied with its base colour.
        MATERIAL_TINT_BY_BASE_COLOUR = 4096;
        /// Flag of a material that reads its subsurface map through the
        /// second texture coordinates.
        MATERIAL_SUBSURFACE_UV1 = 8192;
        /// Number of layers of a layered material.
        LAYER_COUNT = 3;

        /// Number of bits of each of the three components of a packed
        /// tangent, a signed normalised value.
        TANGENT_COMPONENT_BITS = 10;
        /// Number of bits the sign of a packed tangent is shifted by: two
        /// bits holding -1 or 1 as a signed value.
        TANGENT_SIGN_SHIFT = 30;
        /// Number of coefficients of the spherical harmonics of the light
        /// of the sky.
        SKY_IRRADIANCE_COEFFICIENTS = 9;
        /// Number of colours of the overdraw view: the last stands for as
        /// many draws of a pixel as its place, or more.
        OVERDRAW_COLOURS = 6;
        /// Number of colours of the light complexity view: the last stands
        /// for as many lights reaching a pixel as its place, or more.
        LIGHT_COMPLEXITY_COLOURS = 11;
        /// Side of the square of pixels a star's light is shared among, in
        /// pixels: the two by two pixels nearest its exact place, so that it
        /// glides from one pixel to the next as the sky turns.
        STAR_FOOTPRINT_PIXELS = 2;
        /// Number of bits of each channel of a packed vertex colour, an
        /// unsigned normalised value, red in the lowest bits.
        COLOUR_CHANNEL_BITS = 8;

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
        /// Flag of an instance whose material is drawn from both sides:
        /// neither its clusters nor its triangles are left out for facing
        /// away.
        INSTANCE_TWO_SIDED = 16;
        /// Flag of the first run of a level of detail of an instance.
        RUN_STARTS_INSTANCE = 1;

        /// Flag of a draw call of the early pass: it draws what is
        /// remembered as visible and judges nothing on what hides it.
        DRAW_IS_EARLY = 1;
        /// Flag of a draw call whose batch remembers, run by run, which
        /// clusters were visible in the previous frame.
        DRAW_REMEMBERS = 2;
        /// Flag of a draw call that keeps the level of detail each of its
        /// instances shows for the next frame: the late pass of a batch
        /// that remembers, and the draw calls of what is seen through in
        /// it, which no other pass draws.
        DRAW_KEEPS_LEVELS = 4;
        /// Flag of a draw call into a cascade that draws depth alone,
        /// without a fragment shader: the runs of its list are neither cut
        /// out nor fading.
        DRAW_DEPTH_ONLY = 8;
        /// Number of bits the cascade a shadow draw call draws into, or the
        /// view of a light among the views of the frame, is shifted by in
        /// its flags.
        DRAW_CASCADE_SHIFT = 8;
        /// Flag of a shadow draw call into the view of a point or spot
        /// light: its runs are those the CPU listed for the view, every
        /// level of detail of each instance, and the task shader keeps
        /// those the camera's passes chose.
        DRAW_LIGHT_VIEW = 16;
        /// Flag of a draw call whose instances move: its batch says where
        /// each of them was in the previous frame.
        DRAW_MOVES = 32;

        /// Number of fine cascades of the shadows of the sun and the moon.
        FINE_CASCADE_COUNT = 4;
        /// Number of cascades read: the fine ones, then the far one.
        CASCADE_COUNT = 5;
        /// Place of the far cascade read among the cascades: the last.
        FAR_CASCADE = 4;
        /// Place of the far cascade being drawn, a share of its casters in
        /// each frame, after those read.
        DRAWN_FAR_CASCADE = 5;
        /// Number of planes that bound the slice of the view a fine cascade
        /// holds shadows for: near, far, left, right, bottom and top.
        SLICE_PLANE_COUNT = 6;
        /// Number of ways a run is drawn into a cascade: depth alone, then
        /// through the fragment shader that cuts out and fades.
        SHADOW_PATH_COUNT = 2;
        /// The way of the runs drawn depth alone.
        SHADOW_PATH_DEPTH_ONLY = 0;
        /// The way of the runs drawn through the fragment shader.
        SHADOW_PATH_MASKED = 1;
        /// Number of runs one group of the selection pass of the shadows
        /// judges, one per thread.
        SHADOW_SELECT_GROUP_SIZE = 64;
        /// Number of comparisons of the shadow filter, points of a disc
        /// turned by an angle of its own at each pixel, each filtered
        /// bilinearly by the sampler.
        SHADOW_FILTER_SAMPLES = 16;
        /// Which light casts the shadows: the sun.
        SHADOWED_LIGHT_SUN = 0;
        /// Which light casts the shadows: the moon.
        SHADOWED_LIGHT_MOON = 1;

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
        /// Counter of the most point and spot lights that touch one cell of
        /// the light grid, those it has no room for included.
        COUNTER_MOST_LIGHTS_IN_CELL = 16;
        /// Counter of the lights left out of a cell of the light grid that
        /// had no room for them, one per light and cell.
        COUNTER_LIGHTS_LEFT_OUT = 17;
        /// Counter of the probes of indirect light that stand inside
        /// something and give no light.
        COUNTER_PROBES_OFF = 18;
        /// Counter of the probes not updated since they were placed.
        COUNTER_PROBES_WAITING = 19;
        /// Counter of the lights left out of a cell of the lamps of the
        /// probes that had no room for them, one per light and cell.
        COUNTER_PROBE_LAMPS_LEFT_OUT = 20;
        /// Number of counters.
        COUNTER_COUNT = 21;

        /// Descriptor set of what belongs to one frame.
        FRAME_SET = 0;
        /// Binding of the values of the frame.
        FRAME_UNIFORMS_BINDING = 0;
        /// Binding of the counters the shaders add to.
        COUNTERS_BINDING = 1;
        /// Binding of the pyramid of depths.
        PYRAMID_BINDING = 2;
        /// Binding of what the centre of the screen shows: one 64-bit word,
        /// the depth of the nearest surface there in its high half and the
        /// place of its instance among the instances of every batch in its
        /// low half; zero when nothing is drawn there.
        AIMED_BINDING = 3;
        /// Binding of the materials of the frame.
        MATERIALS_BINDING = 4;
        /// Binding of the base colour and occlusion the geometry passes
        /// wrote, read by the lighting pass.
        GBUFFER_BASE_COLOUR_BINDING = 5;
        /// Binding of the normals they wrote.
        GBUFFER_NORMAL_BINDING = 6;
        /// Binding of the roughness, metal and shading model they wrote.
        GBUFFER_SURFACE_BINDING = 7;
        /// Binding of the depth buffer they left.
        SCENE_DEPTH_BINDING = 8;
        /// Binding of the picture in high dynamic range the lighting pass
        /// leaves, read by the pass that brings it to the screen.
        SCENE_COLOUR_BINDING = 9;
        /// Binding of the sky prefiltered by roughness, a cube image.
        SKY_BINDING = 10;
        /// Binding of the table of the environment BRDF.
        ENVIRONMENT_BRDF_BINDING = 11;
        /// Binding of the subsurface colour the geometry passes wrote.
        GBUFFER_SUBSURFACE_BINDING = 12;
        /// Binding of the count of how many times each pixel was drawn,
        /// one word per pixel, row by row: what the overdraw view shows.
        OVERDRAW_BINDING = 13;
        /// Binding of the table of the sky seen from the camera, by
        /// azimuth across and by angle from the zenith down.
        SKY_VIEW_BINDING = 14;
        /// Binding of the haze between the camera and what it sees: a
        /// volume over the screen and the distance, the light it adds and
        /// what it lets through.
        AERIAL_PERSPECTIVE_BINDING = 15;
        /// Binding of the light a white Lambert surface reflects from the
        /// sky, as spherical harmonics, each coefficient already multiplied
        /// by the factor of its harmonic: what multiplies 1, y, z, x, xy,
        /// yz, 3z^2 - 1, xz and x^2 - y^2 of the unit normal.
        SKY_IRRADIANCE_BINDING = 16;
        /// Binding of the table of transmittance of the air, sampled: what
        /// dims the stars.
        TRANSMITTANCE_BINDING = 17;
        /// Binding of the colour map of the moon, sampled.
        MOON_BINDING = 18;
        /// Binding of the values of the shadows of the sun and the moon.
        SHADOW_UNIFORMS_BINDING = 19;
        /// Binding of the shadow maps of the fine cascades, an array of
        /// depths sampled with a comparison.
        CASCADES_BINDING = 20;
        /// Binding of the shadow maps of the far cascade, an array of the
        /// one read and the one drawn, the same.
        FAR_CASCADE_BINDING = 21;
        /// Binding of how much of the sky each pixel sees, from 0 to 1, which
        /// the passes of sky occlusion leave for the lighting pass.
        SKY_VISIBILITY_BINDING = 22;
        /// Binding of the point and spot lights of the frame, those in view
        /// alone, nearest first.
        LIGHTS_BINDING = 23;
        /// Binding of the light grid: for each cell, the number of lights
        /// it lists, then their places among the lights of the frame, in
        /// `LIGHT_CELL_WORDS` words per cell, the cells row by row, then
        /// slice by slice.
        LIGHT_GRID_BINDING = 24;
        /// Binding of the shadow maps of spot lights, an array of depths
        /// sampled with a comparison, one layer per map.
        SPOT_SHADOWS_BINDING = 25;
        /// Binding of the shadow maps of point lights, an array of cubes of
        /// depths sampled with a comparison, one cube per map.
        POINT_SHADOWS_BINDING = 26;
        /// Binding of the shadows of the lights of the frame that cast one,
        /// in the order their lights name them.
        LIGHT_SHADOWS_BINDING = 27;
        /// Binding of the views of the shadow maps of lights of the frame:
        /// one for a spot, six for a point light.
        LIGHT_VIEWS_BINDING = 28;
        /// Binding of the motion the geometry passes wrote: for each pixel,
        /// the offset on screen from where its surface is to where it was
        /// in the previous frame, in shares of the width and height of the
        /// picture, the shift of the camera of either frame left out.
        GBUFFER_MOTION_BINDING = 29;
        /// Binding of the values of the probes of indirect light.
        PROBE_UNIFORMS_BINDING = 30;
        /// Binding of the octahedral maps of the light each probe receives,
        /// one layer per grid.
        PROBE_IRRADIANCE_BINDING = 31;
        /// Binding of the octahedral maps of how far each probe sees, and
        /// the square of it, one layer per grid.
        PROBE_DISTANCE_BINDING = 32;
        /// Binding of the records of the probes.
        PROBE_RECORDS_BINDING = 33;
        /// Binding of the octahedral maps of the light of the surfaces each
        /// probe sees, for reflections, one layer per grid and height.
        PROBE_SEEN_BINDING = 34;
        /// Binding of the octahedral maps of the share of open sky each
        /// probe sees, likewise.
        PROBE_OPEN_SKY_BINDING = 35;

        /// Side of the square of pixels of one tile of the light grid, as
        /// Unreal's light grid.
        LIGHT_TILE_PIXELS = 64;
        /// Number of slices of depth of the light grid, as Unreal's.
        LIGHT_GRID_SLICES = 32;
        /// Most lights one cell of the light grid lists, as Unreal's: those
        /// beyond are left out of it and counted.
        MAX_LIGHTS_PER_CELL = 32;
        /// Number of words of one cell of the light grid: the number of
        /// lights it lists, then a place for each it may list.
        LIGHT_CELL_WORDS = 33;
        /// Most point and spot lights one frame draws: the nearest of
        /// those in view; the others are left out of the frame and counted.
        MAX_VISIBLE_LIGHTS = 1024;
        /// Number of cells one group of the pass that fills the light grid
        /// fills, one per thread.
        LIGHT_GRID_GROUP_SIZE = 64;
        /// Flag of a spot light: its light is held to a cone.
        LIGHT_IS_SPOT = 1;
        /// Most point and spot lights that cast a shadow in one frame, both
        /// reserves together.
        MAX_LIGHT_SHADOWS = 64;
        /// Place of the shadow of a light that casts none in a frame: the
        /// first place beyond the shadows of a frame.
        NO_LIGHT_SHADOW = 64;
        /// Number of views of the shadow map of a point light: the faces of
        /// a cube, in Vulkan's order.
        CUBE_FACE_COUNT = 6;
        /// Most views of the shadow maps of lights one frame holds: six for
        /// each light that casts a shadow.
        MAX_LIGHT_VIEWS = 384;
        /// Number of planes that bound the view of a shadow map of a light:
        /// its four sides, its near plane and the attenuation radius.
        LIGHT_VIEW_PLANE_COUNT = 6;
        /// Flag of the shadow of a point light: its maps are the six faces
        /// of a cube of the array of cubes.
        LIGHT_SHADOW_IS_POINT = 1;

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
        /// Binding of where each instance of a batch that moves was in the
        /// previous frame, one `MotionRecord` per instance: only the batch
        /// of what moves has one, and its draw calls say so.
        MOTIONS_BINDING = 4;

        /// Binding of the level a level of the pyramid is built from.
        PYRAMID_SOURCE_BINDING = 0;
        /// Binding of the level being built.
        PYRAMID_TARGET_BINDING = 1;
        /// Number of texels along each side of the square one group of the
        /// shader that builds the pyramid writes.
        PYRAMID_GROUP_SIDE = 8;

        /// Descriptor set of the passes after the lighting, which bring the
        /// picture to the screen: exposure, bloom and the present pass. The
        /// frame set comes before it.
        POST_SET = 1;
        /// Binding of the values those passes share in a frame.
        POST_UNIFORMS_BINDING = 0;
        /// Binding of the image a pass reads, sampled.
        POST_SOURCE_BINDING = 1;
        /// Binding of the image a pass writes.
        POST_TARGET_BINDING = 2;
        /// Binding of the state of the exposure, kept from one frame to the
        /// next.
        EXPOSURE_BINDING = 3;
        /// Binding of the histogram of the luminance of the picture, one
        /// count per bin.
        HISTOGRAM_BINDING = 4;
        /// Binding of the bloom, sampled by the present pass.
        BLOOM_BINDING = 5;
        /// Number of bins of the histogram.
        HISTOGRAM_BINS = 64;
        /// Number of stops the histogram spans, centred on the base of the
        /// exposure.
        HISTOGRAM_STOPS = 32;
        /// Number of pixels along each side of the square one group of the
        /// histogram reads.
        HISTOGRAM_GROUP_SIDE = 16;
        /// Number of texels along each side of the square one group of the
        /// bloom writes.
        BLOOM_GROUP_SIDE = 8;
        /// Number of halved images the bloom blurs, the first half the
        /// picture.
        BLOOM_LEVELS = 8;
        /// Flag of a pass of the bloom that replaces what the bloom holds
        /// instead of adding to it.
        BLOOM_REPLACES = 1;
        /// Flag of the halving that reads the picture: what it takes is
        /// held to the ceiling of the bloom its constants give.
        BLOOM_CEILED = 2;
        /// Number of steps of a stop the eye comes to rest on, as
        /// `exposure::settled_ev100`.
        SETTLED_STEPS_PER_STOP = 64;

        /// Width of the table of transmittance: what crosses the air from
        /// any height in any direction.
        TRANSMITTANCE_WIDTH = 256;
        /// Height of that table.
        TRANSMITTANCE_HEIGHT = 64;
        /// Steps a ray is marched in to fill the table of transmittance.
        TRANSMITTANCE_STEPS = 40;
        /// Side of the table of the light scattered more than once.
        MULTIPLE_SCATTERING_SIZE = 32;
        /// Steps each of its rays is marched in.
        MULTIPLE_SCATTERING_STEPS = 20;
        /// Rings of equal area of the directions it gathers light from.
        MULTIPLE_SCATTERING_RINGS = 8;
        /// Directions per ring.
        MULTIPLE_SCATTERING_AZIMUTHS = 8;
        /// Width of the table of the sky seen from the camera, a turn of
        /// azimuth.
        SKY_VIEW_WIDTH = 192;
        /// Its height, from the zenith to the nadir.
        SKY_VIEW_HEIGHT = 108;
        /// Steps each of its rays is marched in.
        SKY_VIEW_STEPS = 32;
        /// Side and depth of the volume of the haze between the camera and
        /// what it sees.
        AERIAL_PERSPECTIVE_SIZE = 32;
        /// Side of a face of the first level of the sky prefiltered by
        /// roughness, in texels.
        SKY_FACE_SIZE = 32;
        /// Number of its levels, from a mirror to a roughness of 1.
        SKY_LEVEL_COUNT = 6;
        /// Number of texels along each side of the square one group of a
        /// shader that fills a table of the sky writes.
        SKY_GROUP_SIDE = 8;

        /// Binding of the values of the frame, for the shaders of the sky.
        SKY_PASS_FRAME_BINDING = 0;
        /// Binding of the table of transmittance, read.
        SKY_PASS_TRANSMITTANCE_BINDING = 1;
        /// Binding of the table of multiple scattering, read.
        SKY_PASS_MULTIPLE_SCATTERING_BINDING = 2;
        /// Binding of the table of the sky seen from the camera, read.
        SKY_PASS_SKY_VIEW_BINDING = 3;
        /// Binding of the sky as a cube, read.
        SKY_PASS_CUBE_BINDING = 4;
        /// Binding of the table of transmittance, written.
        SKY_PASS_TRANSMITTANCE_TARGET_BINDING = 5;
        /// Binding of the table of multiple scattering, written.
        SKY_PASS_MULTIPLE_SCATTERING_TARGET_BINDING = 6;
        /// Binding of the table of the sky seen from the camera, written.
        SKY_PASS_SKY_VIEW_TARGET_BINDING = 7;
        /// Binding of the volume of the haze, written.
        SKY_PASS_AERIAL_PERSPECTIVE_TARGET_BINDING = 8;
        /// Binding of the levels of the sky as a cube, written, one view
        /// per level.
        SKY_PASS_CUBE_TARGETS_BINDING = 9;
        /// Binding of the spherical harmonics of the sky, written.
        SKY_PASS_IRRADIANCE_TARGET_BINDING = 10;

        /// Descriptor set of the passes of sky occlusion, after the frame
        /// set and the geometry set.
        SKY_OCCLUSION_SET = 2;
        /// Binding of the acceleration structure of the scene, around the
        /// camera.
        SKY_OCCLUSION_SCENE_BINDING = 0;
        /// Binding of the surfaces the rays meet, one per instance of the
        /// top-level structure: its material and the place of the first
        /// triangle of its mesh among the traced corners, what the custom
        /// index of the instance names.
        SKY_OCCLUSION_SURFACES_BINDING = 1;
        /// Binding of the corners of the traced triangles of every mesh the
        /// rays meet, three places among the vertices of every mesh per
        /// triangle.
        SKY_OCCLUSION_CORNERS_BINDING = 2;
        /// Binding of what the traced pixels stand on: their normal, then
        /// their distance from the camera, zero where the sky shows.
        SKY_OCCLUSION_GUIDE_BINDING = 3;
        /// Binding of how much of the sky each traced pixel sees, gathered
        /// over the frames, and over how many, then once blurred down.
        SKY_OCCLUSION_TRACED_BINDING = 4;
        /// Binding of the same once blurred across.
        SKY_OCCLUSION_BLURRED_BINDING = 5;
        /// Binding of how much of the sky each pixel of the picture sees.
        SKY_OCCLUSION_VISIBILITY_BINDING = 6;
        /// Binding of what the traced pixels stood on in the previous frame,
        /// as the guide.
        SKY_OCCLUSION_PREVIOUS_GUIDE_BINDING = 7;
        /// Binding of how much of the sky each traced pixel saw in the
        /// previous frame, gathered over how many frames, before the blur.
        SKY_OCCLUSION_HISTORY_BINDING = 8;
        /// Number of texels along each side of the square one group of a
        /// pass of sky occlusion writes.
        SKY_OCCLUSION_GROUP_SIDE = 8;
        /// Number of pixels along each side of the square over which the
        /// directions of the rays of sky occlusion are shared out: each of
        /// its pixels casts its own share, each square turns the pattern its
        /// own way, each frame of the cycle of the temporal anti-aliasing
        /// moves it on, and the blur gathers them.
        SKY_RAY_TILE_SIDE = 4;
        /// Number of halvings between the picture and the images the rays
        /// of sky occlusion are traced into: one, half its width and height.
        SKY_OCCLUSION_RESOLUTION_SHIFT = 1;
        /// Flag of a pass of the blur of sky occlusion that runs down the
        /// picture; without it, it runs across.
        SKY_BLUR_DOWN = 1;
        /// Flag of a frame whose sky occlusion keeps nothing of the frames
        /// before it.
        SKY_HISTORY_RESTARTS = 2;

        /// Most nested grids of probes of indirect light.
        MAX_PROBE_GRIDS = 4;
        /// Most rays a probe casts each time it is updated: what the pass
        /// that updates it holds at once.
        MAX_PROBE_RAYS = 256;
        /// One ray in this many of a probe, its first ones, is cast the same
        /// way at every update, as RTXGI's fixed rays: they alone move the
        /// probe and tell whether it stands inside something, so that a
        /// probe near a surface finds its place once and keeps it; the
        /// others turn at each update and alone give its light.
        PROBE_FIXED_RAY_DIVISOR = 4;
        /// Number of texels along each side of the octahedral map of the
        /// light a probe receives, its border left out.
        PROBE_IRRADIANCE_SIDE = 8;
        /// Number of texels along each side of the octahedral maps of how
        /// far a probe sees and of what it sees there, their border left out.
        PROBE_DISTANCE_SIDE = 16;
        /// Number of texels of the border around each octahedral map, which
        /// repeats the texels across its edge so that filtering wraps.
        PROBE_BORDER = 1;
        /// Number of threads of one group of the passes that go through
        /// every probe or every ray.
        PROBE_GROUP_SIZE = 128;
        /// Number of threads along each side of the square one group of the
        /// pass that updates a probe runs: one per texel of its map of
        /// distances, border included.
        PROBE_UPDATE_GROUP_SIDE = 18;
        /// State of a probe not updated since it was placed: it gives no
        /// light.
        PROBE_WAITING = 0;
        /// State of a probe that gives light.
        PROBE_ACTIVE = 1;
        /// State of a probe that stands inside something even moved
        /// within its cell: it gives no light.
        PROBE_OFF = 2;
        /// Shift of the grid of a probe in an entry of the list of the
        /// probes a frame updates, above the place of the probe in its grid.
        PROBE_GRID_SHIFT = 24;
        /// Flag of a frame whose probes give the light of the sky and what
        /// bounces; without it, the sky's harmonics give it, as before the
        /// probes.
        PROBES_ENABLED = 1;
        /// Flag of a frame whose probes settle: each update weighs at least
        /// a fixed share, whatever the time, as the reference images need.
        PROBES_SETTLE = 2;
        /// Flag of a frame whose glowing surfaces light what is around them
        /// through the probes.
        PROBES_EMISSIVE = 8;
        /// Flag of a frame whose shiny surfaces reflect what the probes see.
        PROBES_REFLECTIONS = 16;
        /// Most points whose light of the probes a frame measures.
        MAX_PROBE_SAMPLES = 8;
        /// Descriptor set of the passes of the probes, after the frame set
        /// and the geometry set.
        PROBE_SET = 2;
        /// Binding of the acceleration structure of the scene, around the
        /// camera.
        PROBE_SCENE_BINDING = 0;
        /// Binding of the surfaces the rays meet, as for sky occlusion.
        PROBE_SURFACES_BINDING = 1;
        /// Binding of the corners of the traced triangles, as for sky
        /// occlusion.
        PROBE_CORNERS_BINDING = 2;
        /// Binding of the rays the probes of the frame cast: the light each
        /// brings, then how far it went, below zero when it met the back of
        /// a surface.
        PROBE_RAYS_BINDING = 3;
        /// Binding of the list of the probes the frame updates.
        PROBE_UPDATES_BINDING = 4;
        /// Binding of the maps of the light each probe receives, written.
        PROBE_IRRADIANCE_TARGET_BINDING = 5;
        /// Binding of the maps of how far each probe sees, written.
        PROBE_DISTANCE_TARGET_BINDING = 6;
        /// Binding of the records of the probes, written.
        PROBE_RECORDS_TARGET_BINDING = 7;
        /// Binding of the light of the probes measured at the points of the
        /// frame.
        PROBE_SAMPLES_BINDING = 8;
        /// Binding of what multiplies the light each surface the rays meet
        /// emits, for the probes: 0 for one whose light already lights.
        PROBE_GLOWS_BINDING = 9;
        /// Binding of the point and spot lights that bounce through the
        /// probes, relative to the anchor, whatever the camera looks at.
        PROBE_LAMPS_BINDING = 10;
        /// Binding of the cells around the camera that list them.
        PROBE_LAMP_CELLS_BINDING = 11;
        /// Binding of the maps of the light of the surfaces each probe sees,
        /// written.
        PROBE_SEEN_TARGET_BINDING = 12;
        /// Binding of the maps of the share of open sky each probe sees,
        /// written.
        PROBE_OPEN_SKY_TARGET_BINDING = 13;
        /// Number of nested grids of cells that list them.
        LAMP_GRID_COUNT = 3;
        /// Number of cells of a grid across X and across Y.
        LAMP_CELLS_ACROSS = 32;
        /// Number of cells of a grid up Z.
        LAMP_CELLS_HIGH = 8;
        /// Most lights that bounce through the probes in a frame.
        MAX_PROBE_LAMPS = 1024;

        /// Descriptor set of the lists of the shadows of the sun and the
        /// moon, after the frame set, the geometry set and the batch set.
        SHADOW_LIST_SET = 3;
        /// Binding of the lists: for each cascade drawn and each way, the
        /// places of the runs that cast into it, as the selection pass
        /// leaves them.
        SHADOW_LISTS_BINDING = 0;
        /// Binding of the number of runs of each list.
        SHADOW_COUNTS_BINDING = 1;
        /// Binding of the indirect draw calls of each list, one per share
        /// of at most as many runs as one draw call may start, as
        /// `VkDrawMeshTasksIndirectCommandEXT` lays them out.
        SHADOW_ARGS_BINDING = 2;

        /// Descriptor set of the passes of the temporal anti-aliasing, after
        /// the frame set.
        TEMPORAL_AA_SET = 1;
        /// Binding of the history the previous frame left, sampled.
        TEMPORAL_HISTORY_BINDING = 0;
        /// Binding of the history this frame leaves: written by the
        /// resolve, read by the sharpening.
        TEMPORAL_RESOLVED_BINDING = 1;
        /// Binding of the scene colour, which the sharpening writes the
        /// picture of the frame into.
        TEMPORAL_SCENE_COLOUR_BINDING = 2;
        /// Binding of how much each pixel of the history the previous frame
        /// left varied from frame to frame, sampled.
        TEMPORAL_VARIANCE_HISTORY_BINDING = 3;
        /// Binding of how much each pixel varies, as this frame leaves it.
        TEMPORAL_VARIANCE_RESOLVED_BINDING = 4;
        /// Number of pixels along each side of the square one group of a
        /// pass of the temporal anti-aliasing writes.
        TEMPORAL_AA_GROUP_SIDE = 8;
        /// Flag of a resolve that keeps nothing of the history: the frame is
        /// drawn as if there were none.
        TEMPORAL_RESTARTS = 1;
    }

    /// Values shared by everything drawn in a frame.
    struct FrameUniforms {
        /// Takes a position relative to the camera to clip space.
        clip_from_camera_relative: float4x4,
        /// The inverse: takes a point of clip space back to a position
        /// relative to the camera.
        camera_relative_from_clip: float4x4,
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
        /// Unit vector from any surface towards the sun, then the
        /// illuminance the sun gives above the atmosphere, in lux.
        direction_to_sun: float4,
        /// The illuminance of the sun at the camera, through the
        /// atmosphere, in lux, red, green and blue. The last is unused.
        sun_illuminance: float4,
        /// The same as `direction_to_sun` for the moon.
        direction_to_moon: float4,
        /// The same as `sun_illuminance` for the moon.
        moon_illuminance: float4,
        /// The radius of the ground and of the top of the atmosphere, the
        /// altitude of the camera, all in kilometres, and the share of
        /// light the ground reflects.
        atmosphere_planet: float4,
        /// The Rayleigh scattering of the air at the ground, per kilometre,
        /// red, green and blue, then the height over which it falls by e.
        atmosphere_rayleigh: float4,
        /// The Mie scattering and absorption of the haze at the ground, per
        /// kilometre, the height over which they fall by e, and how much
        /// the haze scatters forward.
        atmosphere_mie: float4,
        /// The absorption of the ozone layer where it is densest, per
        /// kilometre, red, green and blue, then the altitude of its peak.
        atmosphere_ozone: float4,
        /// How far above and below its peak the ozone layer reaches, the
        /// cosine of the angular radius of the sun's disc, and the distance
        /// the haze between the camera and what it sees is worked out to,
        /// in kilometres. The last is unused.
        atmosphere_layers: float4,
        /// The radiance of the night sky's own glow above the air, in
        /// nits, red, green and blue. The last is unused.
        night_sky: float4,
        /// The roughness below which highlights are clamped, the
        /// reflectance of a dielectric at normal incidence, the smallest
        /// cosine the specular terms take, and the exponent of Schlick's
        /// Fresnel: the rules of `shading.rs`.
        shading_rules: float4,
        /// The level of the prefiltered sky a roughness of 1 reads (its
        /// number of levels minus one), then the texels per metre the
        /// texel-density view calls ideal, then the rules of foliage of
        /// `shading.rs`: how far around a leaf the light behind it wraps,
        /// and the alpha of the GGX lobe it scatters through.
        environment: float4,
        /// The rules that keep highlights from flickering, of `shading.rs`:
        /// the variance of a pixel's filter and the most it adds to the square
        /// of alpha, then how much a light the size of the sun or the moon
        /// widens a lobe and the bias of that widening.
        specular_filter: float4,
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
        /// Width of the images the frame is drawn into.
        target_width: uint,
        /// Height of those images.
        target_height: uint,
        /// What every light written to the scene colour is multiplied by,
        /// so that the brightest stay within what half floats hold: the
        /// exposure the picture is expected to be shown at.
        pre_exposure: float,
        /// Number of point and spot lights of the frame; zero when there
        /// are none, and the light grid is then not filled.
        light_count: uint,
        /// Which frame of `TEMPORAL_CYCLE` this is, from 0: what turns the
        /// patterns that change from frame to frame for the temporal
        /// anti-aliasing to smooth (the shift of the camera, the dither of
        /// fades, the disc of the shadow filter, the rays of sky occlusion,
        /// the march of contact shadows). Always 0 while the anti-aliasing
        /// is off, so that they stand still.
        temporal_index: uint,
        /// The colour of the overdraw view for a pixel drawn as many times
        /// as its place, the last for that many times or more, in the
        /// colours of the screen: the ramp of `shading.rs`.
        overdraw_ramp: [float4; 6],
        /// The moon's north in the axes of the world, then what the colour
        /// map of the moon is multiplied by to give the albedo of its disc.
        moon_surface: float4,
        /// The cosine and the sine of the angular radius of the moon's disc,
        /// the radiance per lux of a light spread over one pixel (one over
        /// its solid angle), and the angle one pixel spans, in radians.
        celestial: float4,
        /// Takes a direction of the equatorial frame to the axes of the
        /// world: the turn of the sky.
        world_from_equatorial: float4x4,
        /// Unit vector the camera looks along, in the axes of the world:
        /// what the depth of the light grid is measured along. The last is
        /// unused.
        camera_forward: float4,
        /// The rules of the light grid and of the falloff of point and spot
        /// lights, of `light_grid.rs` and `shading.rs`: the depth at which
        /// the first slice ends, in metres; how many slices span each
        /// natural logarithm of depth beyond it; what is added to the square
        /// of the distance to a light before dividing by it, in square
        /// metres; an unused value.
        light_grid: float4,
        /// The colour of the light complexity view for a pixel reached by as
        /// many lights as its place, the last for that many or more, in the
        /// colours of the screen: the ramp of `shading.rs`.
        light_complexity_ramp: [float4; 11],
        /// How the shadows of point and spot lights are read: the depth
        /// bias and the normal bias, in texels of each light's map, the
        /// radius of the shadow filter in those texels, and an unused value.
        light_shadow_biases: float4,
        /// Takes a position relative to the camera of this frame to the clip
        /// space of the previous frame, the shift of its camera left out:
        /// where a surface that does not move was seen in the previous
        /// frame. A point at infinity, its fourth value zero, moves by the
        /// turn of the camera alone. The projection of this frame, without
        /// its shift, when there is no previous frame.
        previous_clip_from_camera_relative: float4x4,
        /// The shift of the camera of this frame for the temporal
        /// anti-aliasing, in shares of the width and height of the picture,
        /// towards the right and the bottom; zero while it is off. The last
        /// two are unused.
        temporal_jitter: float4,
    }

    /// One point or spot light of a frame, as the light grid and the
    /// passes that light surfaces read it: the rules of `shading.rs`.
    struct LightRecord {
        /// Where the light is relative to the camera, in the axes of the
        /// world, in metres, then its attenuation radius, in metres.
        position_radius: float4,
        /// Its linear colour times its intensity, in candela, red, green
        /// and blue. The last is unused.
        intensity: float4,
        /// For a spot, the unit vector it points along, then the cosine of
        /// its outer half angle.
        direction_cone: float4,
        /// For a spot, one over the difference between the cosines of its
        /// inner and outer half angles.
        cone_scale: float,
        /// Flags of the light.
        flags: uint,
        /// Place of its shadow among the shadows of the lights of the
        /// frame, or `NO_LIGHT_SHADOW` when it casts none.
        shadow: uint,
        /// Unused.
        padding_1: uint,
    }

    /// The shadow of one point or spot light of a frame, as the passes that
    /// light surfaces read it: the rules of `light_shadows.rs`.
    struct LightShadowRecord {
        /// For a spot, takes a position relative to the camera, in the axes
        /// of the world, to the clip space of its map: across and down from
        /// -1 to 1, the distance of the near plane as depth and the depth
        /// ahead of the light as w. Unused for a point light.
        clip_from_camera_relative: float4x4,
        /// The distance of the near plane of its maps, in metres; the size
        /// of one of their texels per metre of depth ahead of the light;
        /// their texels along each side; an unused value.
        projection: float4,
        /// The layer of its map among the maps of spots, or of its cube
        /// among the cubes of point lights.
        layer: uint,
        /// Flags of the shadow.
        flags: uint,
        /// Unused.
        padding_0: uint,
        /// Unused.
        padding_1: uint,
    }

    /// One view of a shadow map of a light, as the passes that draw it
    /// read it: the rules of `light_shadows.rs`.
    struct LightViewRecord {
        /// Takes a position relative to the camera, in the axes of the
        /// world, to the clip space of the view, as
        /// `LightShadowRecord::clip_from_camera_relative`.
        clip_from_camera_relative: float4x4,
        /// The planes that bound what the view sees, each a unit vector
        /// that points inside, then the distance of the camera from it:
        /// its four sides, its near plane, and its far plane at the
        /// attenuation radius.
        planes: [float4; 6],
    }

    /// What the passes that draw the shadows of the sun and the moon and
    /// those that read them share in a frame: the rules of `cascades.rs`.
    struct ShadowUniforms {
        /// For each cascade, the fine ones nearest first then the far one,
        /// three rows of the matrix that takes a position relative to the
        /// camera, in the axes of the world, to its clip space: across, up,
        /// then depth, 1 on the side of the light and 0 on the other. Its
        /// fourth row is 0, 0, 0, 1.
        cascade_rows: [float4; 18],
        /// For each cascade, the size of one of its texels in metres; how
        /// much its depth changes over a metre; then, for the far cascade
        /// read alone, how far from its centre, in clip coordinates, its
        /// shadows start to fade out, and where they are gone.
        cascade_texels: [float4; 6],
        /// For each fine cascade, the planes that bound the slice of the
        /// view it holds shadows for, widened by what its filter and normal
        /// bias reach: each a unit vector that points inside, then the
        /// distance of the camera from it, positions relative to the camera.
        slice_planes: [float4; 24],
        /// Unit vector from any surface towards the light that casts the
        /// shadows. The last is unused.
        to_light: float4,
        /// The depth bias and the normal bias, in texels of a cascade; the
        /// share of the length of the slice of each fine cascade in which it
        /// blends into the next; the radius of the shadow filter, in texels
        /// of a cascade.
        biases: float4,
        /// Where each fine cascade ends, in metres ahead of the camera.
        cascade_ends: float4,
        /// Unit vector the camera looks along, then the distance of its
        /// near plane, in metres.
        camera_forward: float4,
        /// The length of contact shadows, in metres, 0 when they are off;
        /// how thick what the depth buffer holds is taken to be when a
        /// contact shadow passes behind it, in metres; how much farther
        /// than the depth buffer, as a share of the distance, a step must
        /// be to be behind it; unused.
        contact: float4,
        /// Which light casts the shadows: `SHADOWED_LIGHT_SUN` or
        /// `SHADOWED_LIGHT_MOON`.
        shadowed_light: uint,
        /// Which word of each instance the shadow passes read the level of
        /// detail it shows from: the one the camera's passes of the frame
        /// left.
        level_parity: uint,
        /// The layer of the map of the far cascade that is read.
        far_layer: uint,
        /// The smallest a caster may be, in texels of a cascade, before it
        /// is left out of it, when it may be left out at all.
        small_caster_texels: float,
    }

    /// Values of the pass that selects, for one batch, the runs that cast
    /// into each cascade drawn in a frame.
    struct ShadowSelectConstants {
        /// Number of opaque runs of the batch.
        run_count: uint,
        /// Place of the first list of the batch among the lists.
        first_list: uint,
        /// Place of the first entry of that list among the entries of the
        /// lists; the others follow, `list_capacity` entries apart.
        first_entry: uint,
        /// Room of each list of the batch, in runs.
        list_capacity: uint,
        /// Most runs one indirect draw call starts.
        chunk_runs: uint,
        /// Indirect draw calls per list.
        chunk_count: uint,
        /// Which share of the casters of the far cascade the frame draws.
        far_part: uint,
        /// Number of shares the far cascade is drawn in, one a frame.
        far_part_count: uint,
    }

    /// One vertex of a mesh.
    struct VertexRecord {
        /// Position in the mesh's own space, then the first of the first
        /// texture coordinates.
        position_u: float4,
        /// Unit vector out of the surface, then the second of the first
        /// texture coordinates.
        normal_v: float4,
        /// Unit vector along the surface towards growing u, three signed
        /// normalised values of `TANGENT_COMPONENT_BITS` bits, x lowest,
        /// then the sign that orients the third axis of the surface, at
        /// `TANGENT_SIGN_SHIFT`.
        tangent: uint,
        /// Linear colour painted on the vertex: red, green, blue and alpha
        /// as unsigned normalised values of `COLOUR_CHANNEL_BITS` bits, red
        /// lowest.
        colour: uint,
        /// The first of the second texture coordinates, as the bits of a
        /// float.
        uv1_u: uint,
        /// The second of the second texture coordinates, as the bits of a
        /// float.
        uv1_v: uint,
    }

    /// One material: how a surface is drawn.
    struct MaterialRecord {
        /// Linear base colour, then opacity: both multiply the base colour
        /// map.
        base_colour_opacity: float4,
        /// Light emitted, in nits (cd/m²), multiplying the emissive map;
        /// then what multiplies the x and y of the normal map.
        emissive_normal_scale: float4,
        /// Roughness and metal, multiplying the green and blue of their
        /// map; the strength of the occlusion map; the alpha threshold of
        /// a cutout.
        factors: float4,
        /// What multiplies the first texture coordinates of the maps read
        /// through them; for a layered material, the contrast of the
        /// transitions between its layers; an unused value.
        tiling: float4,
        /// For foliage, the linear subsurface colour, multiplying its map;
        /// for glass, the linear tint of its clear part, then how much that
        /// part hides what is behind it.
        transmission: float4,
        /// Place of the base colour map among the textures, or
        /// `NO_TEXTURE`.
        base_colour_map: uint,
        /// Place of the normal map, or `NO_TEXTURE`.
        normal_map: uint,
        /// Place of the occlusion map, read in its red channel, or
        /// `NO_TEXTURE`.
        occlusion_map: uint,
        /// Place of the roughness and metal map, read in its green and
        /// blue channels, or `NO_TEXTURE`.
        roughness_metal_map: uint,
        /// Place of the emissive map, or `NO_TEXTURE`.
        emissive_map: uint,
        /// Flags of the material.
        flags: uint,
        /// Place of the height map, read in its red channel, or
        /// `NO_TEXTURE`.
        height_map: uint,
        /// Place of the subsurface map of foliage, or `NO_TEXTURE`.
        subsurface_map: uint,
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
        /// Linear colour multiplied with the base colour of its material,
        /// then what multiplies the light its material emits.
        tint_emissive: float4,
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
        /// Place of its material among the materials of the frame.
        material: uint,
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
        /// Place of the first instance of the batch among the instances of
        /// every batch: what tells its instances from those of the others
        /// when each is given a colour of its own, and what the centre of
        /// the screen reports.
        instance_offset: uint,
        /// Flags of the call.
        flags: uint,
    }

    /// Values that change with each pass that fills a table of the sky.
    struct SkyPassConstants {
        /// What each sum of the sky by a spherical harmonic is multiplied
        /// by, in their order: the factor of its harmonic, squared, times
        /// its convolution by the clamped cosine. The last three are
        /// unused.
        harmonic_weights: [float4; 3],
        /// The level of the sky as a cube the pass writes.
        level: uint,
        /// The side of a face of that level, in texels.
        level_size: uint,
        /// Unused.
        padding_0: uint,
        /// Unused.
        padding_1: uint,
    }

    /// Values of the building of one level of the pyramid of depths.
    struct PyramidConstants {
        /// Width of the level it is built from.
        source_width: uint,
        /// Height of that level.
        source_height: uint,
    }

    /// Values the passes after the lighting share in a frame: the rules of
    /// `exposure.rs`.
    struct PostUniforms {
        /// Takes linear sRGB to the working colours of the filmic curve:
        /// `ACEScg`, pre-desaturated.
        working_from_srgb: float4x4,
        /// Takes the colours the curve gives, post-desaturated, back to
        /// linear sRGB.
        srgb_from_working: float4x4,
        /// The slope of the filmic curve, then where its toe ends, where its
        /// straight part is matched and where its shoulder starts, in
        /// base-10 logarithms.
        film_curve: float4,
        /// Its black clip, white clip, and the scales of its toe and of its
        /// shoulder.
        film_clips: float4,
        /// The base of the exposure in EV100; how many stops the eye adapts
        /// to light above it and to darkness below it; how fast it follows a
        /// picture that gets brighter, in stops per second.
        exposure: float4,
        /// The shares, 0 to 1, of the darkest pixels below which and above
        /// which the eye does not measure; the seconds since the previous
        /// frame; the pre-exposure of the frame.
        measure: float4,
        /// What the luminance of a pixel is multiplied by for its base-2
        /// logarithm to be the EV100 a reflected-light meter reads; the
        /// ratio between the largest luminance an exposure value records and
        /// the one it names; the EV100 of the lowest end of the histogram;
        /// the stops one of its bins spans.
        meter: float4,
        /// How fast the eye follows a picture that gets darker, in stops per
        /// second.
        speed_down: float,
        /// 1 when the eye settles at once where it comes to rest on the
        /// picture: in the first frame, and in every frame that asks for
        /// it; 0 when it adapts at its speeds.
        eye_settles: uint,
        /// 1 when the view shows light, which is exposed, bloomed and tone
        /// mapped; 0 for the views of data, shown as they are.
        shows_light: uint,
        /// Unused.
        padding: uint,
    }

    /// Values of one pass of the bloom, or of the histogram.
    struct PostConstants {
        /// For a halving, the size of a texel of the source in coordinates
        /// of 0 to 1, then, for the one that reads the picture, the ceiling
        /// of the light it takes; for a blur, the step between two texels it reads in
        /// those coordinates, then its standard deviation in texels; for a
        /// combination, its weight last.
        sampling: float4,
        /// Width of the image written, or of the picture the histogram
        /// reads.
        target_width: uint,
        /// Its height.
        target_height: uint,
        /// How many texels a blur reads on each side of each texel.
        tap_count: uint,
        /// Flags of the pass.
        flags: uint,
    }

    /// Values of one pass of sky occlusion: the rules of `sky_occlusion.rs`.
    struct SkyOcclusionConstants {
        /// How far a ray looks before it counts as seeing the sky, in
        /// metres; how far above its surface it starts, in metres, and how
        /// much farther per metre between the surface and the camera; the
        /// cosine of the widest angle between the normals of two pixels the
        /// blur mixes.
        tracing: float4,
        /// The farthest a pixel may stand from the plane of another for the
        /// blur to mix them, as a share of its distance from the camera; the
        /// standard deviation of the blur, in texels; what a weight of the
        /// upsampling may fall to before the nearest traced pixel is taken
        /// alone; an unused value.
        blur: float4,
        /// Where the camera is from the anchor the top-level structure
        /// places the instances around, in metres: what is added to a
        /// position relative to the camera to trace from it. The last is
        /// unused.
        camera_offset: float4,
        /// How far the camera moved since the previous frame, in metres:
        /// what is added to a position relative to the camera to have it
        /// relative to the camera of that frame; then the most frames the
        /// history of a traced pixel gathers.
        history: float4,
        /// Rays each traced pixel casts.
        rays_per_pixel: uint,
        /// Texels the blur reads on each side of each texel.
        blur_radius: uint,
        /// Flags of the pass.
        flags: uint,
        /// Width of the images the rays are traced into.
        traced_width: uint,
        /// Their height.
        traced_height: uint,
        /// Unused.
        padding_0: uint,
        /// Unused.
        padding_1: uint,
        /// Unused.
        padding_2: uint,
    }

    /// Values of the probes of indirect light that the passes that update
    /// them and those that read them share: the rules of `probes.rs`.
    struct ProbeUniforms {
        /// For each grid, the cell of the world its first probe stands at,
        /// in whole cells along each axis, then the distance between two
        /// probes, in metres.
        grid_origins: [float4; 4],
        /// Where the anchor the top-level structure places the instances
        /// around is in the world, then how far a probe ray looks, in
        /// metres.
        anchor: float4,
        /// How far the point that reads the probes is pushed along its
        /// normal and towards the camera, as shares of the distance between
        /// the probes it reads; then the seconds the light of a probe takes
        /// to reach nine tenths of a change; then the share of each update
        /// while the probes settle.
        biases: float4,
        /// For each grid of cells that list the lights that bounce, the
        /// first cell, in whole cells from the anchor, then the side of its
        /// cells, in metres.
        lamp_grids: [float4; 3],
        /// The points whose light of the probes the frame measures, in the
        /// world.
        sample_positions: [float4; 8],
        /// The unit normal of the surface at each point.
        sample_normals: [float4; 8],
        /// Number of probes of a grid across X.
        probes_x: uint,
        /// Across Y.
        probes_y: uint,
        /// Up Z.
        probes_z: uint,
        /// Number of grids.
        grid_count: uint,
        /// Rays a probe casts each time it is updated.
        rays_per_probe: uint,
        /// Number of probes the frame updates.
        update_count: uint,
        /// Flags of the frame.
        flags: uint,
        /// Number of points whose light the frame measures.
        sample_count: uint,
        /// The time of the frame, in seconds, as the frame counts time.
        now: float,
        /// Number of point and spot lights that bounce; none when the
        /// settings keep them from it.
        lamp_count: uint,
        /// Unused.
        padding_1: uint,
        /// Unused.
        padding_2: uint,
    }

    /// One probe of indirect light, as the passes keep it from frame to
    /// frame.
    struct ProbeRecord {
        /// How far it was moved from its place on the lattice to stand
        /// clear of what is near it, in metres, then the time of its last
        /// update, in seconds, as the frame counts time.
        offset_time: float4,
        /// The cell of the world it stands at along X, as the bits of a
        /// signed integer: a probe whose grid moved on stands somewhere
        /// else and starts afresh.
        cell_x: uint,
        /// Along Y.
        cell_y: uint,
        /// Along Z.
        cell_z: uint,
        /// One of the states of a probe.
        state: uint,
        /// Number of its updates since it was placed.
        update_count: uint,
        /// Unused.
        padding_0: uint,
        /// Unused.
        padding_1: uint,
        /// Unused.
        padding_2: uint,
    }

    /// The state of the exposure, kept on the graphics card from one frame
    /// to the next.
    struct ExposureState {
        /// The EV100 the eye is adapted to, the one it measured on the
        /// picture, the base, then the exposure of the adapted EV100.
        ev100: float4,
    }

    /// Where an instance that moves was in the previous frame: what takes
    /// a point of the instance as it is now, relative to the camera of this
    /// frame, to the same point as the instance was then, still relative to
    /// the camera of this frame. The three columns of its linear part, then
    /// its offset; the last value of each is unused.
    struct MotionRecord {
        /// What the first coordinate of the point is multiplied by.
        x_axis: float4,
        /// What the second coordinate is multiplied by.
        y_axis: float4,
        /// What the third coordinate is multiplied by.
        z_axis: float4,
        /// What is added to the sum.
        offset: float4,
    }

    /// Values of the passes of the temporal anti-aliasing: the rules of
    /// `temporal_aa.rs`.
    struct TemporalAaConstants {
        /// The share of the new frame in the picture; how much the picture
        /// is sharpened; how far the history may stray from the colours
        /// around a pixel, in standard deviations; what the history is
        /// multiplied by to be at the pre-exposure of this frame.
        mixing: float4,
        /// How far the camera moved since the previous frame, in metres,
        /// then the share of its distance by which a surface may seem to
        /// have come nearer or gone farther before the history at its pixel
        /// is taken for that of another surface.
        camera_motion: float4,
        /// Flags of the resolve.
        flags: uint,
        /// How far the history of a still pixel may stray from the colours
        /// around it, in deviations of that pixel from frame to frame.
        still_history_spread: float,
        /// Motion below which a pixel is still, in pixels.
        still_motion_pixels: float,
        /// Motion from which a pixel moves fully, in pixels: between the
        /// two, its history strays less and less as it moves faster.
        moving_motion_pixels: float,
        /// The share of the new frame in a pixel that has stood still long
        /// enough; the number of frames it takes to come down to it from
        /// the share of a moving pixel; unused; unused.
        still_mixing: float4,
    }
}
