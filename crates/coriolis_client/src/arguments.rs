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

/// The argument that follows `--replay <file>` and is followed by the hour
/// of the world the flight is replayed at.
const HOUR_ARGUMENT: &str = "--hour";

/// The hours of a day, the end excluded: what `--hour` may be.
const DAY_HOURS: std::ops::Range<f64> = 0.0..24.0;

/// The argument that draws the reference images and compares them.
const REFERENCE_IMAGES_ARGUMENT: &str = "--reference-images";

/// The argument that measures how still the picture of some reference views
/// stays, and how grainy while the camera moves.
const STABILITY_ARGUMENT: &str = "--stability";

/// The argument that follows `--reference-images` and is followed by the
/// views to make references of.
const ACCEPT_ARGUMENT: &str = "--accept";

/// What starts every argument, and so ends the list of views that follows
/// `--accept`.
const ARGUMENT_START: &str = "--";

/// How to start the client, shown when the command line is not understood.
pub(crate) const USAGE: &str = "usage: coriolis_client [--connect <address>:<port> | --scene <name> \
    | --replay <file> [--hour <hour>] | --reference-images [--accept <view> <view>...] | --stability]\n\
    Without argument, the client plays alone on a server it runs inside itself, on the scene \
    of data/server.ron.\n\
    --connect joins a dedicated server, on the scene that server simulates.\n\
    --scene plays alone on that scene: test_ground or district.\n\
    --replay replays a recorded flight, such as data/flights/district.ron, writes its \
    report under reports/ and closes.\n\
    --hour replays it at that hour of local solar time, from 0 to 24, such as 22 for the street \
    lamps lit, instead of the afternoon of the reference images.\n\
    --reference-images draws the views of data/reference_views.ron without a window, compares \
    them with the references under docs/reference-images/, writes a page under \
    reports/reference-images/ and closes; it fails when a view differs or is new.\n\
    --reference-images --accept draws the views named and makes them the references.\n\
    --stability draws the views named in data/stability.ron without a window, measures how \
    much their picture changes from frame to frame and how grainy it is while the camera \
    moves, writes its report under reports/stability/ and closes.";

/// The server a client plays on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerChoice {
    /// A server the client runs inside itself, to play alone, on this scene
    /// when one is given and else on the scene of the server settings.
    Internal(Option<SampleScene>),
    /// A dedicated server reached over the network.
    Remote(SocketAddr),
}

/// What is asked of the reference images.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReferenceOrder {
    /// Drawing every view and comparing it with its reference.
    Compare,
    /// Drawing the views of these names and making them the references.
    Accept(Vec<String>),
    /// Measuring how much the picture of some views changes from frame to
    /// frame, and how grainy it is while the camera moves.
    Stability,
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Launch {
    /// Playing on a server.
    Play(ServerChoice),
    /// Replaying a camera flight, then closing.
    Replay {
        /// The file of the flight.
        flight: PathBuf,
        /// The hour of the world it is replayed at, when one is asked.
        hour: Option<f64>,
    },
    /// Drawing the reference images, then closing.
    ReferenceImages(ReferenceOrder),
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
        "--connect, --scene, --replay, --reference-images and --stability cannot be combined: \
         a dedicated server chooses its scene, a flight is replayed on the scene it was \
         recorded on, and each reference image names its scene"
    )]
    Conflict,
    /// Views to accept were given without asking for the reference images.
    #[error("--accept follows --reference-images, and is followed by the names of views")]
    AcceptAlone,
    /// An hour was given without a flight to replay.
    #[error("--hour follows --replay <file>, and is followed by an hour from 0 to 24")]
    HourAlone,
    /// The hour asked for is not one.
    #[error("{0} is not an hour of the day: it must be a number from 0 to 24")]
    BadHour(String),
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
    let mut arguments = arguments.into_iter().peekable();
    let mut launch = None;
    while let Some(argument) = arguments.next() {
        if argument == REFERENCE_IMAGES_ARGUMENT {
            if launch
                .replace(Launch::ReferenceImages(ReferenceOrder::Compare))
                .is_some()
            {
                return Err(ArgumentError::Conflict);
            }
            continue;
        }
        if argument == STABILITY_ARGUMENT {
            if launch
                .replace(Launch::ReferenceImages(ReferenceOrder::Stability))
                .is_some()
            {
                return Err(ArgumentError::Conflict);
            }
            continue;
        }
        if argument == ACCEPT_ARGUMENT {
            let mut views = Vec::new();
            while let Some(view) = arguments.next_if(|next| !next.starts_with(ARGUMENT_START)) {
                views.push(view);
            }
            if views.is_empty() {
                return Err(ArgumentError::MissingValue(ACCEPT_ARGUMENT));
            }
            match &mut launch {
                Some(Launch::ReferenceImages(order @ ReferenceOrder::Compare)) => {
                    *order = ReferenceOrder::Accept(views);
                }
                _ => return Err(ArgumentError::AcceptAlone),
            }
            continue;
        }
        if argument == HOUR_ARGUMENT {
            let value = arguments
                .next()
                .ok_or(ArgumentError::MissingValue(HOUR_ARGUMENT))?;
            let asked = value
                .parse::<f64>()
                .ok()
                .filter(|hour| DAY_HOURS.contains(hour))
                .ok_or(ArgumentError::BadHour(value))?;
            match &mut launch {
                Some(Launch::Replay {
                    hour: hour @ None, ..
                }) => *hour = Some(asked),
                _ => return Err(ArgumentError::HourAlone),
            }
            continue;
        }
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
            _ => Launch::Replay {
                flight: PathBuf::from(value),
                hour: None,
            },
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
            Ok(Launch::Replay {
                flight: PathBuf::from("data/flights/district.ron"),
                hour: None,
            })
        );
    }

    #[test]
    fn a_flight_is_replayed_at_the_hour_asked() {
        assert_eq!(
            asked(&["--replay", "flight.ron", "--hour", "22.5"]),
            Ok(Launch::Replay {
                flight: PathBuf::from("flight.ron"),
                hour: Some(22.5),
            })
        );
        for hour in ["24", "-1", "noon"] {
            assert_eq!(
                asked(&["--replay", "flight.ron", "--hour", hour]),
                Err(ArgumentError::BadHour(hour.to_owned()))
            );
        }
        assert_eq!(
            asked(&["--replay", "flight.ron", "--hour"]),
            Err(ArgumentError::MissingValue("--hour"))
        );
        for arguments in [
            &["--hour", "22", "--replay", "flight.ron"][..],
            &["--scene", "district", "--hour", "22"],
            &["--replay", "flight.ron", "--hour", "22", "--hour", "23"],
        ] {
            assert_eq!(asked(arguments), Err(ArgumentError::HourAlone));
        }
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
    fn the_reference_images_are_drawn_or_named_views_accepted() {
        assert_eq!(
            asked(&["--reference-images"]),
            Ok(Launch::ReferenceImages(ReferenceOrder::Compare))
        );
        assert_eq!(
            asked(&["--reference-images", "--accept", "avenue", "room"]),
            Ok(Launch::ReferenceImages(ReferenceOrder::Accept(vec![
                "avenue".to_owned(),
                "room".to_owned()
            ])))
        );
        assert_eq!(
            asked(&["--reference-images", "--accept"]),
            Err(ArgumentError::MissingValue("--accept"))
        );
        assert_eq!(
            asked(&["--accept", "avenue"]),
            Err(ArgumentError::AcceptAlone)
        );
        assert_eq!(
            asked(&[
                "--reference-images",
                "--accept",
                "avenue",
                "--accept",
                "room"
            ]),
            Err(ArgumentError::AcceptAlone)
        );
    }

    #[test]
    fn the_measure_of_stability_stands_alone() {
        assert_eq!(
            asked(&["--stability"]),
            Ok(Launch::ReferenceImages(ReferenceOrder::Stability))
        );
        for arguments in [
            &["--stability", "--reference-images"][..],
            &["--reference-images", "--stability"],
            &["--stability", "--scene", "district"],
            &["--replay", "flight.ron", "--stability"],
        ] {
            assert_eq!(asked(arguments), Err(ArgumentError::Conflict));
        }
        assert_eq!(
            asked(&["--stability", "--accept", "avenue"]),
            Err(ArgumentError::AcceptAlone)
        );
    }

    #[test]
    fn the_reference_images_exclude_a_server_a_scene_and_a_flight() {
        for arguments in [
            ["--reference-images", "--connect", "127.0.0.1:27015"],
            ["--scene", "district", "--reference-images"],
            ["--reference-images", "--replay", "flight.ron"],
            ["--reference-images", "--scene", "district"],
        ] {
            assert_eq!(asked(&arguments), Err(ArgumentError::Conflict));
        }
        assert_eq!(
            asked(&["--reference-images", "--reference-images"]),
            Err(ArgumentError::Conflict)
        );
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
