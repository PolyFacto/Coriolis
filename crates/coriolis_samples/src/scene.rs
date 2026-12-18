//! The sample scenes, by name.

use std::fmt;

/// A sample scene of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SampleScene {
    /// The grey test ground: a room, a firing lane and a movement course.
    #[default]
    TestGround,
    /// The district: an avenue, streets, buildings and thousands of
    /// repeated objects.
    District,
}

impl SampleScene {
    /// Every sample scene.
    pub const ALL: [Self; 2] = [Self::TestGround, Self::District];

    /// The name of the scene in data files, on the command line and
    /// between a server and its clients.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::TestGround => "test_ground",
            Self::District => "district",
        }
    }

    /// The scene of that name, if there is one.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scene| scene.name() == name)
    }

    /// The names of every sample scene, as a sentence lists them.
    #[must_use]
    pub fn names() -> String {
        Self::ALL.map(Self::name).join(" or ")
    }
}

impl fmt::Display for SampleScene {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_is_found_by_its_name_and_only_by_it() {
        for scene in SampleScene::ALL {
            assert_eq!(SampleScene::from_name(scene.name()), Some(scene));
            assert_eq!(scene.to_string(), scene.name());
        }
        assert_eq!(SampleScene::from_name("District"), None);
        assert_eq!(SampleScene::from_name(""), None);
        assert_eq!(SampleScene::names(), "test_ground or district");
        assert_eq!(SampleScene::default(), SampleScene::TestGround);
    }
}
