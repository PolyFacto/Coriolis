//! What the command line asks of the client.

use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;

use coriolis_samples::SampleScene;
use thiserror::Error;

/// The argument that is followed by the address of a server to join.
const CONNECT_ARGUMENT: &str = "--connect";

/// The argument that is followed by the name of the scene to play alone on.
const SCENE_ARGUMENT: &str = "--scene";

/// The argument that is followed by the file of a camera flight to replay.
const REPLAY_ARGUMENT: &str = "--replay";

/// How to start the client, shown when the command line is not understood.
pub(crate) const USAGE: &str = "usage: coriolis_client [--connect <address>:<port> | --scene <name> | --replay <file>]\n\
    Without argument, the client plays alone on a server it runs inside itself, on the scene \
    of data/server.ron.\n\
    --connect joins a dedicated server, on the scene that server simulates.\n\
    --scene plays alone on that scene: test_ground or district.\n\
    --replay replays a recorded flight, such as data/flights/district.ron, writes its \
    report under reports/ and closes.";

/// The server a client plays on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerChoice {
    /// A server the client runs inside itself, to play alone, on this scene
    /// when one is given and else on the scene of the server settings.
    Internal(Option<SampleScene>),
    /// A dedicated server reached over the network.
    Remote(SocketAddr),
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Launch {
    /// Playing on a server.
    Play(ServerChoice),
    /// Replaying the camera flight of this file, then closing.
    Replay(PathBuf),
}

/// Reason the command line is not understood.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ArgumentError {
    /// An argument the client does not know.
    #[error("{0} is not an argument of the client")]
    Unknown(String),
    /// Nothing follows an argument that needs a value.
    #[error("{0} must be followed by a value")]
    MissingValue(&'static str),
    /// The address of the server leads nowhere.
    #[error("{address} is not the address of a server, such as 127.0.0.1:27015: {reason}")]
    BadAddress {
        /// What was given as an address.
        address: String,
        /// Why it cannot be used.
        reason: String,
    },
    /// The scene asked for does not exist.
    #[error("{} is not a scene: it must be {}", .0, SampleScene::names())]
    UnknownScene(String),
    /// Two arguments that exclude each other were given.
    #[error(
        "--connect, --scene and --replay cannot be combined: a dedicated server chooses its \
         scene, and a flight is replayed on the scene it was recorded on"
    )]
    Conflict,
}

/// The address of a server, as given on the command line.
fn server_address(address: &str) -> Result<SocketAddr, ArgumentError> {
    let bad_address = |reason: String| ArgumentError::BadAddress {
        address: address.to_owned(),
        reason,
    };
    address
        .to_socket_addrs()
        .map_err(|error| bad_address(error.to_string()))?
        .next()
        .ok_or_else(|| bad_address("no machine has this name".to_owned()))
}

/// Reads the arguments that follow the program's name.
pub(crate) fn launch(arguments: impl IntoIterator<Item = String>) -> Result<Launch, ArgumentError> {
    let mut arguments = arguments.into_iter();
    let mut launch = None;
    while let Some(argument) = arguments.next() {
        let name = [CONNECT_ARGUMENT, SCENE_ARGUMENT, REPLAY_ARGUMENT]
            .into_iter()
            .find(|name| *name == argument)
            .ok_or(ArgumentError::Unknown(argument))?;
        let value = arguments.next().ok_or(ArgumentError::MissingValue(name))?;
        let asked = match name {
            CONNECT_ARGUMENT => Launch::Play(ServerChoice::Remote(server_address(&value)?)),
            SCENE_ARGUMENT => {
                let scene =
                    SampleScene::from_name(&value).ok_or(ArgumentError::UnknownScene(value))?;
                Launch::Play(ServerChoice::Internal(Some(scene)))
            }
            _ => Launch::Replay(PathBuf::from(value)),
        };
        if launch.replace(asked).is_some() {
            return Err(ArgumentError::Conflict);
        }
    }
    Ok(launch.unwrap_or(Launch::Play(ServerChoice::Internal(None))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(arguments: &[&str]) -> Result<Launch, ArgumentError> {
        launch(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    #[test]
    fn no_argument_plays_on_the_internal_server_on_the_scene_of_its_settings() {
        assert_eq!(asked(&[]), Ok(Launch::Play(ServerChoice::Internal(None))));
    }

    #[test]
    fn an_address_and_a_port_join_that_server() {
        let expected: SocketAddr = "192.168.1.20:27015".parse().unwrap();
        assert_eq!(
            asked(&["--connect", "192.168.1.20:27015"]),
            Ok(Launch::Play(ServerChoice::Remote(expected)))
        );
    }

    #[test]
    fn a_scene_is_chosen_for_the_internal_server() {
        for scene in SampleScene::ALL {
            assert_eq!(
                asked(&["--scene", scene.name()]),
                Ok(Launch::Play(ServerChoice::Internal(Some(scene))))
            );
        }
        assert_eq!(
            asked(&["--scene", "nowhere"]),
            Err(ArgumentError::UnknownScene("nowhere".to_owned()))
        );
    }

    #[test]
    fn a_flight_is_replayed_from_its_file() {
        assert_eq!(
            asked(&["--replay", "data/flights/district.ron"]),
            Ok(Launch::Replay(PathBuf::from("data/flights/district.ron")))
        );
    }

    #[test]
    fn what_is_not_understood_is_refused() {
        assert_eq!(
            asked(&["--join"]),
            Err(ArgumentError::Unknown("--join".to_owned()))
        );
        for name in ["--connect", "--scene", "--replay"] {
            assert_eq!(asked(&[name]), Err(ArgumentError::MissingValue(name)));
        }
        assert!(matches!(
            asked(&["--connect", "192.168.1.20"]),
            Err(ArgumentError::BadAddress { .. })
        ));
    }

    #[test]
    fn a_dedicated_server_a_scene_and_a_flight_exclude_each_other() {
        for arguments in [
            ["--connect", "127.0.0.1:27015", "--scene", "district"],
            ["--scene", "district", "--replay", "flight.ron"],
            ["--replay", "flight.ron", "--connect", "127.0.0.1:27015"],
            ["--scene", "district", "--scene", "test_ground"],
        ] {
            assert_eq!(asked(&arguments), Err(ArgumentError::Conflict));
        }
    }
}
