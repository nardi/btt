//! The arguments of a command that the page calls, and the reason a command fails.
//!
//! The commands and the code that receives them from the page both use these types, so the
//! types are in a module that both can import.

use btt_model::CommandError;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// Why a command failed.
pub(crate) enum Failure {
    /// An error the frontend shows to the traveller.
    Command(CommandError),
    /// A call the frontend should never make, such as an unknown command.
    Other(String),
}

impl From<CommandError> for Failure {
    fn from(error: CommandError) -> Self {
        Self::Command(error)
    }
}

/// The arguments of a command, by name.
pub(crate) struct Arguments(Map<String, Value>);

impl Arguments {
    /// Parses the JSON object that the frontend sends.
    pub(crate) fn parse(json: &str) -> Result<Self, String> {
        match serde_json::from_str::<Value>(json) {
            Ok(Value::Object(map)) => Ok(Self(map)),
            Ok(Value::Null) => Ok(Self(Map::new())),
            Ok(_) => Err("the arguments are not an object".to_owned()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Reads one argument.
    pub(crate) fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, Failure> {
        let value = self.0.get(name).cloned().unwrap_or(Value::Null);
        serde_json::from_value(value)
            .map_err(|error| Failure::Other(format!("the argument `{name}` is wrong: {error}")))
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for reading the arguments of a command.

    use btt_model::{CommandError, TripId};

    use crate::command::{Arguments, Failure};

    /// A command reads each of its arguments by name, as the type that it expects.
    #[test]
    fn an_argument_is_read_by_name() {
        let trip_id = TripId::new_v7();
        let json = format!(r#"{{"tripId": "{}", "enabled": true}}"#, trip_id.0);

        let arguments = Arguments::parse(&json).unwrap();

        assert!(
            arguments
                .get::<TripId>("tripId")
                .is_ok_and(|id| id == trip_id)
        );
        assert!(
            arguments
                .get::<bool>("enabled")
                .is_ok_and(|enabled| enabled)
        );
    }

    /// An argument that the page does not send reads as `null`.
    ///
    /// An optional argument can be left out, and a required argument is reported with its name.
    #[test]
    fn a_missing_argument_is_null() {
        let arguments = Arguments::parse("null").unwrap();

        assert!(
            arguments
                .get::<Option<String>>("note")
                .is_ok_and(|note| note.is_none())
        );
        let Err(Failure::Other(message)) = arguments.get::<String>("name") else {
            panic!("A required argument that is missing must be a failure.");
        };
        assert!(message.starts_with("the argument `name` is wrong:"));
    }

    /// An error of a domain operation reaches the page as it is, so the page can explain it.
    #[test]
    fn a_command_error_is_kept() {
        let trip_id = TripId::new_v7();

        let failure = Failure::from(CommandError::TripNotOpen(trip_id));

        assert!(matches!(
            failure,
            Failure::Command(CommandError::TripNotOpen(id)) if id == trip_id
        ));
    }

    /// Text that is not a JSON object is not a set of arguments.
    #[test]
    fn other_text_is_rejected() {
        assert_eq!(
            Arguments::parse("[1, 2]").err().as_deref(),
            Some("the arguments are not an object")
        );
        assert!(Arguments::parse("{").is_err());
    }
}
