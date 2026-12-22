//! Compiles the Slang shaders to SPIR-V with the `slangc` tool, after
//! writing the Slang file that declares what they share with the Rust code.
//!
//! `slangc` is looked up in the `SLANGC` environment variable, then in the
//! Vulkan SDK named by `VULKAN_SDK`, then on the `PATH`.

use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Environment variable that names the `slangc` executable to use.
const SLANGC_VARIABLE: &str = "SLANGC";

/// Environment variable that names the Vulkan SDK directory.
const VULKAN_SDK_VARIABLE: &str = "VULKAN_SDK";

/// Directories of a Vulkan SDK that may hold its tools, depending on the
/// platform.
const SDK_TOOL_DIRECTORIES: [&str; 2] = ["Bin", "bin"];

/// Name of the compiler executable, without its platform suffix.
const SLANGC_NAME: &str = "slangc";

/// Directory of the shader sources, relative to this crate.
const SHADER_DIRECTORY: &str = "shaders";

/// Slang file written to the build output directory, which the shaders
/// include: the constants and structures of `src/shader_interface.rs`.
const INTERFACE_FILE: &str = "shader_interface.slang";

/// Source of the interface, relative to this crate.
const INTERFACE_SOURCE: &str = "src/shader_interface.rs";

/// Alignment and size, in bytes, of a 32-bit value in a shader structure.
const WORD_BYTES: usize = 4;

/// Alignment and size, in bytes, of a vector of four floats.
const VECTOR_BYTES: usize = 16;

/// Size, in bytes, of a matrix of four vectors.
const MATRIX_BYTES: usize = 64;

/// One field of a structure shared with the shaders.
struct Field {
    name: &'static str,
    /// Its type, as the interface spells it.
    kind: &'static str,
}

/// How a field is declared in Slang, with its alignment and its size in
/// bytes.
fn slang_field(structure: &str, field: &Field) -> Result<(String, usize, usize), String> {
    let Field { name, kind } = field;
    match *kind {
        "uint" => Ok((format!("uint {name}"), WORD_BYTES, WORD_BYTES)),
        "float" => Ok((format!("float {name}"), WORD_BYTES, WORD_BYTES)),
        "float4" => Ok((format!("float4 {name}"), VECTOR_BYTES, VECTOR_BYTES)),
        "float4x4" => Ok((format!("float4x4 {name}"), VECTOR_BYTES, MATRIX_BYTES)),
        array => array
            .strip_prefix("[float4;")
            .and_then(|rest| rest.strip_suffix(']'))
            .and_then(|length| length.trim().parse::<usize>().ok())
            .map(|length| {
                (
                    format!("float4 {name}[{length}]"),
                    VECTOR_BYTES,
                    VECTOR_BYTES * length,
                )
            })
            .ok_or_else(|| format!("{structure}.{name} has a type shaders cannot share: {kind}")),
    }
}

/// Declares a structure in Slang, after checking that Slang lays it out as
/// Rust does: every field on its alignment without padding before it, and
/// none after the last.
fn slang_structure(name: &str, fields: &[Field]) -> Result<String, String> {
    let mut text = format!("struct {name}\n{{\n");
    let (mut offset, mut widest) = (0, WORD_BYTES);
    for field in fields {
        let (declaration, alignment, size) = slang_field(name, field)?;
        if offset % alignment != 0 {
            return Err(format!(
                "{name}.{} would be padded in the shaders: move it or add padding before it",
                field.name
            ));
        }
        let _ = writeln!(text, "    {declaration};");
        offset += size;
        widest = widest.max(alignment);
    }
    if offset % widest != 0 {
        return Err(format!(
            "{name} would be padded at its end in the shaders: add padding to it"
        ));
    }
    text.push_str("};\n\n");
    Ok(text)
}

/// Turns the interface into the function that writes it in Slang.
macro_rules! shader_interface {
    (
        constants {
            $($(#[$constant_meta:meta])* $constant:ident = $value:literal;)*
        }
        $(
            $(#[$structure_meta:meta])*
            struct $structure:ident {
                $($(#[$field_meta:meta])* $field:ident: $kind:tt,)*
            }
        )*
    ) => {
        /// The interface between the Rust code and the shaders, in Slang.
        fn interface_text() -> Result<String, String> {
            let mut text = String::from(
                "// Written by the build script from src/shader_interface.rs.\n\n",
            );
            $(
                let _ = writeln!(text, "#define {} {}", stringify!($constant), $value);
            )*
            text.push('\n');
            $(
                text.push_str(&slang_structure(
                    stringify!($structure),
                    &[$(Field {
                        name: stringify!($field),
                        kind: stringify!($kind),
                    },)*],
                )?);
            )*
            Ok(text)
        }
    };
}

include!("src/shader_interface.rs");

/// One shader stage to compile.
struct ShaderStage {
    /// Source file inside [`SHADER_DIRECTORY`].
    source: &'static str,
    /// Function the stage starts at.
    entry_point: &'static str,
    /// Kind of stage, as `slangc` spells it.
    kind: &'static str,
    /// File written to the build output directory.
    output: &'static str,
}

/// Every shader stage the renderer embeds.
const STAGES: [ShaderStage; 42] = [
    ShaderStage {
        source: "clusters.slang",
        entry_point: "task_main",
        kind: "amplification",
        output: "clusters.task.spv",
    },
    ShaderStage {
        source: "clusters.slang",
        entry_point: "mesh_main",
        kind: "mesh",
        output: "clusters.mesh.spv",
    },
    ShaderStage {
        source: "clusters.slang",
        entry_point: "fragment_main",
        kind: "fragment",
        output: "clusters.frag.spv",
    },
    ShaderStage {
        source: "clusters.slang",
        entry_point: "transparent_main",
        kind: "fragment",
        output: "transparent.frag.spv",
    },
    ShaderStage {
        source: "shadow_casting.slang",
        entry_point: "shadow_select_main",
        kind: "compute",
        output: "shadow_select.comp.spv",
    },
    ShaderStage {
        source: "shadow_casting.slang",
        entry_point: "shadow_task_main",
        kind: "amplification",
        output: "shadow.task.spv",
    },
    ShaderStage {
        source: "shadow_casting.slang",
        entry_point: "shadow_depth_mesh_main",
        kind: "mesh",
        output: "shadow_depth.mesh.spv",
    },
    ShaderStage {
        source: "shadow_casting.slang",
        entry_point: "shadow_mesh_main",
        kind: "mesh",
        output: "shadow.mesh.spv",
    },
    ShaderStage {
        source: "shadow_casting.slang",
        entry_point: "shadow_fragment_main",
        kind: "fragment",
        output: "shadow.frag.spv",
    },
    ShaderStage {
        source: "deferred.slang",
        entry_point: "fullscreen_main",
        kind: "vertex",
        output: "deferred.vert.spv",
    },
    ShaderStage {
        source: "deferred.slang",
        entry_point: "lighting_main",
        kind: "fragment",
        output: "lighting.frag.spv",
    },
    ShaderStage {
        source: "stars.slang",
        entry_point: "star_vertex_main",
        kind: "vertex",
        output: "stars.vert.spv",
    },
    ShaderStage {
        source: "stars.slang",
        entry_point: "star_fragment_main",
        kind: "fragment",
        output: "stars.frag.spv",
    },
    ShaderStage {
        source: "post.slang",
        entry_point: "histogram_main",
        kind: "compute",
        output: "histogram.comp.spv",
    },
    ShaderStage {
        source: "post.slang",
        entry_point: "adapt_main",
        kind: "compute",
        output: "adapt.comp.spv",
    },
    ShaderStage {
        source: "post.slang",
        entry_point: "downsample_main",
        kind: "compute",
        output: "downsample.comp.spv",
    },
    ShaderStage {
        source: "post.slang",
        entry_point: "blur_main",
        kind: "compute",
        output: "blur.comp.spv",
    },
    ShaderStage {
        source: "post.slang",
        entry_point: "combine_main",
        kind: "compute",
        output: "combine.comp.spv",
    },
    ShaderStage {
        source: "post.slang",
        entry_point: "present_main",
        kind: "fragment",
        output: "present.frag.spv",
    },
    ShaderStage {
        source: "depth_pyramid.slang",
        entry_point: "reduce_main",
        kind: "compute",
        output: "depth_pyramid.comp.spv",
    },
    ShaderStage {
        source: "sky.slang",
        entry_point: "transmittance_main",
        kind: "compute",
        output: "sky_transmittance.comp.spv",
    },
    ShaderStage {
        source: "sky.slang",
        entry_point: "multiple_scattering_main",
        kind: "compute",
        output: "sky_multiple_scattering.comp.spv",
    },
    ShaderStage {
        source: "sky.slang",
        entry_point: "sky_view_main",
        kind: "compute",
        output: "sky_view.comp.spv",
    },
    ShaderStage {
        source: "sky.slang",
        entry_point: "aerial_perspective_main",
        kind: "compute",
        output: "sky_aerial_perspective.comp.spv",
    },
    ShaderStage {
        source: "sky.slang",
        entry_point: "sky_cube_main",
        kind: "compute",
        output: "sky_cube.comp.spv",
    },
    ShaderStage {
        source: "sky.slang",
        entry_point: "prefilter_main",
        kind: "compute",
        output: "sky_prefilter.comp.spv",
    },
    ShaderStage {
        source: "sky.slang",
        entry_point: "irradiance_main",
        kind: "compute",
        output: "sky_irradiance.comp.spv",
    },
    ShaderStage {
        source: "sky_occlusion.slang",
        entry_point: "trace_main",
        kind: "compute",
        output: "sky_trace.comp.spv",
    },
    ShaderStage {
        source: "sky_occlusion.slang",
        entry_point: "blur_main",
        kind: "compute",
        output: "sky_blur.comp.spv",
    },
    ShaderStage {
        source: "sky_occlusion.slang",
        entry_point: "upsample_main",
        kind: "compute",
        output: "sky_upsample.comp.spv",
    },
    ShaderStage {
        source: "probes.slang",
        entry_point: "scroll_main",
        kind: "compute",
        output: "probe_scroll.comp.spv",
    },
    ShaderStage {
        source: "probes.slang",
        entry_point: "lamp_main",
        kind: "compute",
        output: "probe_lamps.comp.spv",
    },
    ShaderStage {
        source: "probes.slang",
        entry_point: "trace_main",
        kind: "compute",
        output: "probe_trace.comp.spv",
    },
    ShaderStage {
        source: "probes.slang",
        entry_point: "update_main",
        kind: "compute",
        output: "probe_update.comp.spv",
    },
    ShaderStage {
        source: "probes.slang",
        entry_point: "sample_main",
        kind: "compute",
        output: "probe_sample.comp.spv",
    },
    ShaderStage {
        source: "probe_view.slang",
        entry_point: "probe_vertex_main",
        kind: "vertex",
        output: "probe_view.vert.spv",
    },
    ShaderStage {
        source: "probe_view.slang",
        entry_point: "probe_fragment_main",
        kind: "fragment",
        output: "probe_view.frag.spv",
    },
    ShaderStage {
        source: "temporal_aa.slang",
        entry_point: "resolve_main",
        kind: "compute",
        output: "temporal_resolve.comp.spv",
    },
    ShaderStage {
        source: "temporal_aa.slang",
        entry_point: "sharpen_main",
        kind: "compute",
        output: "temporal_sharpen.comp.spv",
    },
    ShaderStage {
        source: "light_culling.slang",
        entry_point: "light_grid_main",
        kind: "compute",
        output: "light_grid.comp.spv",
    },
    ShaderStage {
        source: "lines.slang",
        entry_point: "vertex_main",
        kind: "vertex",
        output: "lines.vert.spv",
    },
    ShaderStage {
        source: "lines.slang",
        entry_point: "fragment_main",
        kind: "fragment",
        output: "lines.frag.spv",
    },
];

fn slangc_path() -> PathBuf {
    if let Some(path) = env::var_os(SLANGC_VARIABLE) {
        return path.into();
    }
    let executable = format!("{SLANGC_NAME}{}", env::consts::EXE_SUFFIX);
    if let Some(sdk) = env::var_os(VULKAN_SDK_VARIABLE) {
        for directory in SDK_TOOL_DIRECTORIES {
            let candidate = Path::new(&sdk).join(directory).join(&executable);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    executable.into()
}

fn compile(
    slangc: &Path,
    stage: &ShaderStage,
    output_directory: &Path,
) -> Result<(), Box<dyn Error>> {
    let source = Path::new(SHADER_DIRECTORY).join(stage.source);
    let output = Command::new(slangc)
        .arg(&source)
        .args(["-target", "spirv", "-matrix-layout-column-major"])
        .arg("-I")
        .arg(output_directory)
        .args(["-entry", stage.entry_point, "-stage", stage.kind])
        .arg("-o")
        .arg(output_directory.join(stage.output))
        .output()
        .map_err(|error| {
            format!(
                "could not run {}: {error}. Install a Vulkan SDK that ships slangc, \
                 or set {SLANGC_VARIABLE} to its path.",
                slangc.display()
            )
        })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "slangc failed on {} ({}):\n{}",
            source.display(),
            stage.entry_point,
            String::from_utf8_lossy(&output.stderr)
        )
        .into())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed={SHADER_DIRECTORY}");
    println!("cargo::rerun-if-changed={INTERFACE_SOURCE}");
    println!("cargo::rerun-if-env-changed={SLANGC_VARIABLE}");
    println!("cargo::rerun-if-env-changed={VULKAN_SDK_VARIABLE}");

    let output_directory = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(output_directory.join(INTERFACE_FILE), interface_text()?)?;
    let slangc = slangc_path();
    for stage in &STAGES {
        compile(&slangc, stage, &output_directory)?;
    }
    Ok(())
}
