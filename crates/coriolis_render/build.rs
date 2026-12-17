//! Compiles the Slang shaders to SPIR-V with the `slangc` tool.
//!
//! `slangc` is looked up in the `SLANGC` environment variable, then in the
//! Vulkan SDK named by `VULKAN_SDK`, then on the `PATH`.

use std::env;
use std::error::Error;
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
const STAGES: [ShaderStage; 4] = [
    ShaderStage {
        source: "mesh.slang",
        entry_point: "vertex_main",
        kind: "vertex",
        output: "mesh.vert.spv",
    },
    ShaderStage {
        source: "mesh.slang",
        entry_point: "fragment_main",
        kind: "fragment",
        output: "mesh.frag.spv",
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
    println!("cargo::rerun-if-env-changed={SLANGC_VARIABLE}");
    println!("cargo::rerun-if-env-changed={VULKAN_SDK_VARIABLE}");

    let output_directory = PathBuf::from(env::var("OUT_DIR")?);
    let slangc = slangc_path();
    for stage in &STAGES {
        compile(&slangc, stage, &output_directory)?;
    }
    Ok(())
}
