//! The shadow maps of the sun and the moon on the graphics card: an array
//! of the fine cascades and the far cascade, the pipeline that draws into
//! them and the values the passes that read them share, as `cascades.rs`
//! places them. Each frame draws the fine cascades; the far one is drawn
//! again only when `cascades::FarCascade` says so, and keeps its picture in
//! between.
//!
//! The shadows are drawn after the geometry passes of the camera, which
//! leave the level of detail of each instance for them, and before the
//! lighting pass, which reads them. Their draw calls go through the
//! cluster pipeline, with the task shader of the camera: the renderer
//! records them, through the closure given to [`ShadowMaps::record`].

use std::sync::Arc;

use ash::vk;

use crate::atmosphere::SkyLights;
use crate::buffer::Buffer;
use crate::cascades::{
    CASCADE_BLEND_SHARE, Cascade, CascadeView, DEFAULT_SHADOW_RESOLUTIONS, FINE_CASCADES,
    FarCascade, LightBasis, ShadowResolutions, ShadowSettings, ShadowedLight, far_fade,
    fine_cascades,
};
use crate::cluster_pipeline::{ClusterPipeline, TASK_SHADER};
use crate::depth_pyramid::DEPTH_READ_LAYOUT;
use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, Gpu};
use crate::interface::{
    DRAW_CASCADE_SHIFT, DRAW_CASTS_SHADOW, FAR_CASCADE, FRAME_SET, GEOMETRY_SET, ShadowUniforms,
};
use crate::pipeline::{Blend, DepthUse, PipelineDescription, Shape, create_graphics_pipeline};
use crate::projection::pixels_as_f32;
use crate::renderer::{Camera, DEPTH_RANGE, NEAR_PLANE};
use crate::texture::{
    DEPTH_STAGES, GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout,
    subresource_range,
};
use crate::timing::Mark;

/// Compiled mesh stage of `shaders/shadow_casting.slang`.
const SHADOW_MESH_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shadow.mesh.spv"));

/// Compiled fragment stage of `shaders/shadow_casting.slang`.
const SHADOW_FRAGMENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shadow.frag.spv"));

/// Rows of the matrix of a cascade the shaders get: across, up and depth.
const CASCADE_ROWS: usize = 3;

/// Depth a shadow map is cleared to: the farthest from the light, where
/// nothing casts.
const CLEARED_DEPTH: f32 = 0.0;

/// How thick what the depth buffer holds is taken to be when a contact
/// shadow passes behind it, in metres: behind more than that, the step has
/// passed behind it rather than into it.
const CONTACT_THICKNESS: f32 = 0.1;

/// How much farther than the depth buffer, as a share of the distance from
/// the camera, a step of a contact shadow must be to be behind it: what
/// keeps a surface from shadowing itself through the precision of depth.
const CONTACT_DEPTH_TOLERANCE: f32 = 0.002;

/// A shadow map whose previous picture is discarded once the frames before
/// are done reading it, about to be drawn to.
const SHADOW_MAP_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::from_raw(
        vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
    ),
    source_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
    destination_stage: DEPTH_STAGES,
};

/// A shadow map just drawn, about to be read by the passes that light.
const SHADOW_MAP_TO_READABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    new_layout: DEPTH_READ_LAYOUT,
    source_access: vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: DEPTH_STAGES,
    destination_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
};

/// What the shadows of a frame are drawn from.
pub(crate) struct ShadowFrame<'a> {
    /// Where the scene is seen from.
    pub(crate) camera: &'a Camera,
    /// Width over height of the picture.
    pub(crate) aspect_ratio: f32,
    /// The sun and the moon.
    pub(crate) sky: &'a SkyLights,
    /// How shadows are drawn.
    pub(crate) settings: &'a ShadowSettings,
    /// Which copy of the state of each instance holds the level of detail
    /// the passes of the camera chose in the frame.
    pub(crate) level_parity: u32,
}

/// What a frame draws into the shadow maps.
#[derive(Clone, Copy)]
pub(crate) struct ShadowPass {
    /// Whether it draws the far cascade again.
    draws_far: bool,
}

/// The images of the shadow maps, at the resolutions of the client.
struct Targets {
    gpu: Arc<Gpu>,
    resolutions: ShadowResolutions,
    /// The fine cascades, one layer each, nearest first.
    fine: GpuImage,
    /// A view of each layer of `fine`, to draw into.
    fine_layers: [vk::ImageView; FINE_CASCADES],
    far: GpuImage,
}

impl Targets {
    fn new(gpu: &Arc<Gpu>, resolutions: ShadowResolutions) -> Result<Self, RenderError> {
        let usage = vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED;
        let square = |side| vk::Extent2D {
            width: side,
            height: side,
        };
        let layers = u32::try_from(FINE_CASCADES).map_err(|_| RenderError::ResourceTooLarge)?;
        let fine = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "fine shadow cascades",
                format: DEPTH_FORMAT,
                extent: square(resolutions.cascades),
                mip_levels: 1,
                usage,
                aspect: vk::ImageAspectFlags::DEPTH,
                kind: ImageKind::Layers(layers),
            },
        )?;
        let far = GpuImage::new(
            gpu,
            &ImageDescription {
                name: "far shadow cascade",
                format: DEPTH_FORMAT,
                extent: square(resolutions.far),
                mip_levels: 1,
                usage,
                aspect: vk::ImageAspectFlags::DEPTH,
                kind: ImageKind::Flat,
            },
        )?;
        let mut targets = Self {
            gpu: Arc::clone(gpu),
            resolutions,
            fine,
            fine_layers: [vk::ImageView::null(); FINE_CASCADES],
            far,
        };
        for (layer, view) in (0..layers).zip(&mut targets.fine_layers) {
            let view_info = vk::ImageViewCreateInfo::default()
                .image(targets.fine.handle())
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(DEPTH_FORMAT)
                .subresource_range(
                    subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1)
                        .base_array_layer(layer)
                        .layer_count(1),
                );
            // SAFETY: the image belongs to this device and has this layer;
            // each view is stored as soon as it exists, so that a later
            // failure still destroys it on drop.
            *view = unsafe { gpu.device.create_image_view(&view_info, None)? };
        }
        Ok(targets)
    }

    /// Each map a frame draws into: its view, its side in texels and the
    /// cascade it holds.
    fn drawn(&self, pass: ShadowPass) -> impl Iterator<Item = (vk::ImageView, u32, u32)> + '_ {
        let fine = (0_u32..)
            .zip(self.fine_layers)
            .map(|(cascade, view)| (view, self.resolutions.cascades, cascade));
        let far = pass
            .draws_far
            .then_some((self.far.view(), self.resolutions.far, FAR_CASCADE));
        fine.chain(far)
    }
}

impl Drop for Targets {
    fn drop(&mut self) {
        // SAFETY: the views belong to this device, destroying a null view is
        // allowed, and the renderer waits for the device to be idle before
        // dropping resources.
        unsafe {
            for view in self.fine_layers {
                self.gpu.device.destroy_image_view(view, None);
            }
        }
    }
}

/// The shadow maps, the pipeline that draws them and the values each frame
/// in flight reads them with.
pub(crate) struct ShadowMaps {
    gpu: Arc<Gpu>,
    /// Draws the depth of what casts into one cascade.
    pipeline: vk::Pipeline,
    /// Compares a depth with the shadow maps, filtered bilinearly when the
    /// graphics card can.
    sampler: vk::Sampler,
    targets: Targets,
    /// The values of the shadows of each frame in flight.
    uniforms: Vec<Buffer>,
    far: FarCascade,
}

impl ShadowMaps {
    /// Builds the shadow maps at the resolutions the renderer starts with,
    /// drawn through the layout of `clusters`, and points the set of each
    /// frame in flight, `frame_sets` in the order of the frames, to them
    /// and to values of its own.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        clusters: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<Self, RenderError> {
        let filter = if gpu
            .optimal_features(DEPTH_FORMAT)
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)
        {
            vk::Filter::LINEAR
        } else {
            vk::Filter::NEAREST
        };
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(filter)
            .min_filter(filter)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .compare_enable(true)
            // Lit where the point is at least as near the light as what
            // the map holds: depth grows towards the light.
            .compare_op(vk::CompareOp::GREATER_OR_EQUAL);
        let targets = Targets::new(gpu, DEFAULT_SHADOW_RESOLUTIONS)?;
        let mut uniforms = Vec::with_capacity(frame_sets.len());
        for _ in frame_sets {
            uniforms.push(Buffer::cpu_writable(
                gpu,
                "shadow uniforms",
                size_of::<ShadowUniforms>(),
                vk::BufferUsageFlags::UNIFORM_BUFFER,
            )?);
        }
        let mut shadows = Self {
            gpu: Arc::clone(gpu),
            pipeline: vk::Pipeline::null(),
            sampler: vk::Sampler::null(),
            targets,
            uniforms,
            far: FarCascade::new(),
        };
        // SAFETY: the device is alive and `sampler_info` is fully
        // initialised; the sampler is stored at once, so that a later
        // failure still destroys it on drop.
        shadows.sampler = unsafe { gpu.device.create_sampler(&sampler_info, None)? };
        // Every surface casts from both sides, and nothing is written but
        // depth.
        shadows.pipeline = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Clusters {
                    task_shader: TASK_SHADER,
                    mesh_shader: SHADOW_MESH_SHADER,
                },
                fragment_shader: Some(SHADOW_FRAGMENT_SHADER),
                cull_mode: vk::CullModeFlags::NONE,
                layout: clusters.layout(),
                color_formats: &[],
                blend: Blend::Replace,
                depth: DepthUse::TestedAndWritten,
            },
        )?;
        shadows.write_sets(clusters, frame_sets);
        Ok(shadows)
    }

    /// Points the set of each frame in flight, in the order of the frames,
    /// to its values and to the shadow maps. No frame that uses them may
    /// still be drawing.
    fn write_sets(&self, clusters: &ClusterPipeline, frame_sets: &[vk::DescriptorSet]) {
        for (set, uniforms) in frame_sets.iter().zip(&self.uniforms) {
            clusters.write_shadows(
                *set,
                uniforms.handle(),
                [self.targets.fine.view(), self.targets.far.view()],
                self.sampler,
            );
        }
    }

    /// Makes the shadow maps `resolutions` texels wide, once every frame
    /// is drawn, and points the sets of the frames in flight to them.
    /// Nothing happens when they already are.
    ///
    /// # Errors
    ///
    /// Fails when the graphics card has no room for the new maps, or when
    /// the driver reports an error.
    pub(crate) fn set_resolutions(
        &mut self,
        resolutions: ShadowResolutions,
        clusters: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<(), RenderError> {
        if resolutions == self.targets.resolutions {
            return Ok(());
        }
        // SAFETY: the device is alive; waiting has no other requirement.
        unsafe { self.gpu.device.device_wait_idle()? };
        self.targets = Targets::new(&self.gpu, resolutions)?;
        self.write_sets(clusters, frame_sets);
        self.far.forget();
        Ok(())
    }

    /// Places the cascades of a frame drawn into slot `slot`, writes the
    /// values its passes read them with, and says what it draws.
    pub(crate) fn prepare(
        &mut self,
        slot: usize,
        frame: &ShadowFrame<'_>,
    ) -> Result<ShadowPass, RenderError> {
        let camera = frame.camera;
        let light = ShadowedLight::of(frame.sky, camera.position);
        let basis = LightBasis::towards(light.direction(frame.sky));
        let view = CascadeView {
            position: camera.position,
            forward: camera.forward.normalize_or_zero(),
            vertical_fov: camera.vertical_fov,
            aspect_ratio: frame.aspect_ratio,
        };
        let fine = fine_cascades(
            &view,
            basis,
            frame.settings,
            self.targets.resolutions.cascades,
        );
        let (far, draws_far) = self.far.next(
            camera.position,
            basis,
            frame.settings,
            self.targets.resolutions.far,
        );
        let uniforms = shadow_uniforms(
            &fine,
            &far,
            &view,
            frame.settings,
            light,
            frame.level_parity,
        );
        self.uniforms
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?
            .write(bytemuck::bytes_of(&uniforms))?;
        Ok(ShadowPass { draws_far })
    }

    /// Records the drawing of the shadow maps of `pass`, through the sets
    /// `frame_set` and `geometry_set` of the layout of `clusters`, then
    /// leaves them to be read. `draw` records the draw calls of every
    /// opaque batch of the frame, with the flags it is given. The command
    /// buffer must be outside a rendering scope, after the geometry passes
    /// of the frame.
    pub(crate) fn record(
        &self,
        commands: vk::CommandBuffer,
        pass: ShadowPass,
        clusters: &ClusterPipeline,
        sets: (vk::DescriptorSet, vk::DescriptorSet),
        mark: &dyn Fn(Mark),
        draw: &dyn Fn(u32),
    ) {
        mark(Mark::ShadowsStart);
        let device = &self.gpu.device;
        let depth_range = subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1);
        let images = [
            Some(self.targets.fine.handle()),
            pass.draws_far.then_some(self.targets.far.handle()),
        ];
        for image in images.into_iter().flatten() {
            change_layout(device, commands, image, depth_range, SHADOW_MAP_TO_DRAWABLE);
        }
        for (view, side, cascade) in self.targets.drawn(pass) {
            if cascade == FAR_CASCADE {
                mark(Mark::FarCascadeStart);
            }
            let extent = vk::Extent2D {
                width: side,
                height: side,
            };
            let depth_attachment = vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(vk::ClearValue {
                    depth_stencil: vk::ClearDepthStencilValue {
                        depth: CLEARED_DEPTH,
                        stencil: 0,
                    },
                });
            let rendering_info = vk::RenderingInfo::default()
                .render_area(extent.into())
                .layer_count(1)
                .depth_attachment(&depth_attachment);
            let viewport = vk::Viewport::default()
                .width(pixels_as_f32(side))
                .height(pixels_as_f32(side))
                .min_depth(DEPTH_RANGE.0)
                .max_depth(DEPTH_RANGE.1);
            // SAFETY: the command buffer is recording outside a rendering
            // scope, the view is of a map in the layout given here, the
            // pipeline draws into depth alone and both sets belong to its
            // layout.
            unsafe {
                device.cmd_begin_rendering(commands, &rendering_info);
                device.cmd_set_viewport(commands, 0, &[viewport]);
                device.cmd_set_scissor(commands, 0, &[extent.into()]);
                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
                for (set, descriptors) in [(FRAME_SET, sets.0), (GEOMETRY_SET, sets.1)] {
                    device.cmd_bind_descriptor_sets(
                        commands,
                        vk::PipelineBindPoint::GRAPHICS,
                        clusters.layout(),
                        set,
                        &[descriptors],
                        &[],
                    );
                }
            }
            draw(DRAW_CASTS_SHADOW | (cascade << DRAW_CASCADE_SHIFT));
            // SAFETY: rendering was begun above on this command buffer.
            unsafe { device.cmd_end_rendering(commands) };
        }
        if !pass.draws_far {
            mark(Mark::FarCascadeStart);
        }
        for image in images.into_iter().flatten() {
            change_layout(device, commands, image, depth_range, SHADOW_MAP_TO_READABLE);
        }
        mark(Mark::ShadowsEnd);
    }
}

impl Drop for ShadowMaps {
    fn drop(&mut self) {
        // SAFETY: both objects belong to this device, destroying null
        // handles is allowed, and the renderer waits for the device to be
        // idle before dropping resources.
        unsafe {
            self.gpu.device.destroy_pipeline(self.pipeline, None);
            self.gpu.device.destroy_sampler(self.sampler, None);
        }
    }
}

/// The values the passes of a frame seen as `view` read the shadows with:
/// the fine cascades `fine` and the far cascade `far` of `light`, as
/// `settings` gives them, with the level of detail of each instance from
/// copy `level_parity` of its state.
fn shadow_uniforms(
    fine: &[Cascade; FINE_CASCADES],
    far: &Cascade,
    view: &CascadeView,
    settings: &ShadowSettings,
    light: ShadowedLight,
    level_parity: u32,
) -> ShadowUniforms {
    let mut uniforms = ShadowUniforms {
        to_light: fine[0].basis.to_light.extend(0.0).to_array(),
        biases: [
            settings.depth_bias,
            settings.normal_bias,
            CASCADE_BLEND_SHARE,
            0.0,
        ],
        cascade_ends: settings.cascade_ends,
        camera_forward: view.forward.extend(NEAR_PLANE).to_array(),
        contact: [
            settings.contact_length,
            CONTACT_THICKNESS,
            CONTACT_DEPTH_TOLERANCE,
            0.0,
        ],
        shadowed_light: light.code(),
        level_parity,
        ..bytemuck::Zeroable::zeroed()
    };
    let cascades = fine.iter().chain([far]);
    let places = uniforms
        .cascade_rows
        .chunks_exact_mut(CASCADE_ROWS)
        .zip(&mut uniforms.cascade_texels);
    for ((rows, texels), cascade) in places.zip(cascades) {
        for (row, value) in rows.iter_mut().zip(cascade.rows(view.position)) {
            *row = value.to_array();
        }
        *texels = [cascade.texel(), 1.0 / cascade.depth_span(), 0.0, 0.0];
    }
    let (fade_start, fade_end) = far_fade(far, settings);
    if let Some(texels) = uniforms.cascade_texels.last_mut() {
        texels[2] = fade_start;
        texels[3] = fade_end;
    }
    uniforms
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Vec3, Vec4};

    use super::*;
    use crate::atmosphere::AtmosphereLight;
    use crate::cascades::far_cascade;
    use crate::interface::{CASCADE_COUNT, SHADOWED_LIGHT_MOON};

    #[test]
    fn the_shaders_get_the_rows_of_each_cascade_in_order() {
        let settings = ShadowSettings {
            cascade_ends: [4.0, 15.0, 50.0, 150.0],
            far_distance: 1000.0,
            far_interval: 4,
            depth_bias: 1.0,
            normal_bias: 1.5,
            contact_length: 0.25,
        };
        let view = CascadeView {
            position: Vec3::new(100.0, -20.0, 2.0),
            forward: Vec3::Y,
            vertical_fov: 1.0,
            aspect_ratio: 1.5,
        };
        let sky = SkyLights {
            sun: AtmosphereLight {
                direction: Vec3::new(0.0, 0.3, -1.0),
                illuminance_lux: 120_000.0,
            },
            moon: AtmosphereLight {
                direction: Vec3::new(0.2, 0.3, 1.0),
                illuminance_lux: 0.26,
            },
        };
        let light = ShadowedLight::of(&sky, view.position);
        assert_eq!(light, ShadowedLight::Moon);
        let basis = LightBasis::towards(light.direction(&sky));
        let resolutions = DEFAULT_SHADOW_RESOLUTIONS;
        let fine = fine_cascades(&view, basis, &settings, resolutions.cascades);
        let far = far_cascade(view.position, basis, &settings, resolutions.far);
        let uniforms = shadow_uniforms(&fine, &far, &view, &settings, light, 1);
        assert_eq!(
            uniforms.cascade_rows.len(),
            CASCADE_ROWS * CASCADE_COUNT as usize
        );
        let point = view.position + Vec3::new(3.0, 40.0, -1.0);
        let relative = (point - view.position).extend(1.0);
        for (place, cascade) in fine.iter().chain([&far]).enumerate() {
            let rows = &uniforms.cascade_rows[place * CASCADE_ROWS..(place + 1) * CASCADE_ROWS];
            let clip = cascade.clip_of(point);
            for (row, expected) in rows.iter().zip(clip.to_array()) {
                assert!((Vec4::from_array(*row).dot(relative) - expected).abs() < 1e-4);
            }
            assert!((uniforms.cascade_texels[place][0] - cascade.texel()).abs() < f32::EPSILON);
        }
        let (fade_start, fade_end) = far_fade(&far, &settings);
        assert_eq!(
            uniforms.cascade_texels[FAR_CASCADE as usize][2..],
            [fade_start, fade_end]
        );
        assert_eq!(uniforms.shadowed_light, SHADOWED_LIGHT_MOON);
        assert_eq!(uniforms.level_parity, 1);
        assert!(
            uniforms
                .cascade_ends
                .iter()
                .zip(settings.cascade_ends)
                .all(|(given, end)| (given - end).abs() < f32::EPSILON)
        );
    }
}