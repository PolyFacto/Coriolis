//! The Coriolis content importer.
//!
//! Started in the directory of a project, it imports every model of the
//! `content/` folder into the `imported/` cache, without a window: for
//! machines that run no client, such as one that only hosts a dedicated
//! server. Models the cache already holds as they are take no time.

use std::process::ExitCode;

use coriolis_core::content::ContentFolders;
use coriolis_core::{ENGINE_BUILD, ProgramRole, logging};
use coriolis_import::{ImportOutcome, Importer};

fn main() -> ExitCode {
    if let Err(error) = logging::init_console_logging() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    tracing::info!("{}", ENGINE_BUILD.startup_banner(ProgramRole::Importer));

    let folders = ContentFolders::beside_program();
    if !folders.content.is_dir() {
        tracing::error!(
            "there is no {} folder here: start this program in the directory of the project",
            folders.content.display()
        );
        return ExitCode::FAILURE;
    }
    let report = Importer::new(folders).import_all();
    for problem in &report.problems {
        tracing::error!("{}: {}", problem.file, problem.reason);
    }
    for (model, result) in &report.models {
        match result {
            Ok(imported) => {
                let outcome = match imported.outcome {
                    ImportOutcome::Imported => "imported",
                    ImportOutcome::UpToDate => "up to date",
                };
                tracing::info!("{model}: {outcome}");
                for warning in &imported.warnings {
                    tracing::warn!("{model}: {warning}");
                }
            }
            Err(error) => tracing::error!("{error}"),
        }
    }
    let failures = report.failure_count();
    tracing::info!(
        "{} imported, {} up to date, {failures} failed",
        report.imported_count(),
        report.up_to_date_count(),
    );
    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
