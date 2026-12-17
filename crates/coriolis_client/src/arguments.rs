//! What the command line asks of the client.

use std::net::{SocketAddr, ToSocketAddrs};

use thiserror::Error;

/// The argument that is followed by the address of a server to join.
const CONNECT_ARGUMENT: &str = "--connect";

/// How to start the client, shown when the command line is not understood.
pub(crate) const USAGE: &str = "usage: coriolis_client [--connect <address>:<port>]\n\
    Without --connect, the client plays alone on a server it runs inside itself.";

/// The server a client plays on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerChoice {
    /// A server the client runs inside itself, to play alone.
    Internal,
    /// A dedicated server reached over the network.
    Remote(SocketAddr),
}

/// Reason the command line is not understood.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ArgumentError {
    /// An argument the client does not know.
    #[error("{0} is not an argument of the client")]
    Unknown(String),
    /// No address follows the argument that asks to join a server.
    #[error("--connect must be followed by the address of a server, such as 127.0.0.1:27015")]
    MissingAddress,
    /// The address of the server leads nowhere.
    #[error("{address} is not the address of a server, such as 127.0.0.1:27015: {reason}")]
    BadAddress {
        /// What was given as an address.
        address: String,
        /// Why it cannot be used.
        reason: String,
    },
}

/// Reads the arguments that follow the program's name.
pub(crate) fn server_choice(
    arguments: impl IntoIterator<Item = String>,
) -> Result<ServerChoice, ArgumentError> {
    let mut arguments = arguments.into_iter();
    let mut choice = ServerChoice::Internal;
    while let Some(argument) = arguments.next() {
        if argument != CONNECT_ARGUMENT {
            return Err(ArgumentError::Unknown(argument));
        }
        let address = arguments.next().ok_or(ArgumentError::MissingAddress)?;
        let bad_address = |reason: String| ArgumentError::BadAddress {
            address: address.clone(),
            reason,
        };
        let resolved = address
            .to_socket_addrs()
            .map_err(|error| bad_address(error.to_string()))?
            .next()
            .ok_or_else(|| bad_address("no machine has this name".to_owned()))?;
        choice = ServerChoice::Remote(resolved);
    }
    Ok(choice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(arguments: &[&str]) -> Result<ServerChoice, ArgumentError> {
        server_choice(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    #[test]
    fn no_argument_plays_on_the_internal_server() {
        assert_eq!(choice(&[]), Ok(ServerChoice::Internal));
    }

    #[test]
    fn an_address_and_a_port_join_that_server() {
        let expected: SocketAddr = "192.168.1.20:27015".parse().unwrap();
        assert_eq!(
            choice(&["--connect", "192.168.1.20:27015"]),
            Ok(ServerChoice::Remote(expected))
        );
    }

    #[test]
    fn what_is_not_understood_is_refused() {
        assert_eq!(
            choice(&["--join"]),
            Err(ArgumentError::Unknown("--join".to_owned()))
        );
        assert_eq!(choice(&["--connect"]), Err(ArgumentError::MissingAddress));
        assert!(matches!(
            choice(&["--connect", "192.168.1.20"]),
            Err(ArgumentError::BadAddress { .. })
        ));
    }
}
