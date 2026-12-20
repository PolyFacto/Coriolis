//! Writes the textures the samples generate by code into the content folder
//! of the repository, as PNG files: the layers of the layered wall of the
//! material gallery (brick, plaster and dirt, each with its base colour,
//! normal, ORM and height maps) and the dirt of the panes of its window. They
//! are committed and imported as any texture exported from Substance Painter
//! is; run this again only when the generated textures change, which a test
//! of the import notices.
//!
//! `cargo run -p coriolis_import --example sample_textures`

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use coriolis_import::encode_png;
use coriolis_samples::sample_textures;

fn main() -> ExitCode {
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
    for (name, image) in sample_textures() {
        let file = content.join(&name);
        let written = encode_png(&image)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                if let Some(folder) = file.parent() {
                    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
                }
                fs::write(&file, bytes).map_err(|error| error.to_string())
            });
        match written {
            Ok(()) => println!("{name}"),
            Err(error) => {
                eprintln!("{name} cannot be written: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
