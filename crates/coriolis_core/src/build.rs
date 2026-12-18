//! Identity of the running build.

use std::fmt;

/// Name under which the engine identifies itself.
const ENGINE_NAME: &str = "Coriolis";

/// Identity of a build, reported at startup and in diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildInfo {
    /// Product name.
    pub name: &'static str,
    /// Semantic version of the workspace.
    pub version: &'static str,
}

/// The build this code was compiled into.
pub const ENGINE_BUILD: BuildInfo = BuildInfo {
    name: ENGINE_NAME,
    version: env!("CARGO_PKG_VERSION"),
};

impl BuildInfo {
    /// Line a program prints when it starts, naming the build and its role.
    #[must_use]
    pub fn startup_banner(&self, role: ProgramRole) -> String {
        format!("{self} {role}")
    }
}

impl fmt::Display for BuildInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.name, self.version)
    }
}

/// Which Coriolis program is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramRole {
    /// The game client a player launches.
    Client,
    /// The authoritative dedicated server that runs a raid.
    DedicatedServer,
    /// The command-line program that imports a content folder.
    Importer,
}

impl fmt::Display for ProgramRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Client => "client",
            Self::DedicatedServer => "dedicated server",
            Self::Importer => "content import",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: BuildInfo = BuildInfo {
        name: "Sample",
        version: "1.2.3",
    };

    #[test]
    fn build_info_displays_name_then_version() {
        assert_eq!(SAMPLE.to_string(), "Sample 1.2.3");
    }

    #[test]
    fn startup_banner_names_the_role() {
        assert_eq!(
            SAMPLE.startup_banner(ProgramRole::Client),
            "Sample 1.2.3 client"
        );
        assert_eq!(
            SAMPLE.startup_banner(ProgramRole::DedicatedServer),
            "Sample 1.2.3 dedicated server"
        );
    }

    #[test]
    fn engine_build_uses_the_workspace_version() {
        assert_eq!(ENGINE_BUILD.version, env!("CARGO_PKG_VERSION"));
    }
}
