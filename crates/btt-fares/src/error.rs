//! `FareDataError`, the error for a data file that does not match what the crate expects.
//!
//! The readers of all data files return it, so it is in a module that imports none of them.

use thiserror::Error;

/// A data file that does not match what the crate expects.
#[derive(Debug, Error)]
pub enum FareDataError {
    /// A TOML file could not be parsed.
    #[error("invalid fare data in {file}: {source}")]
    Invalid {
        /// The file name.
        file: &'static str,
        /// What the parser reported.
        source: toml::de::Error,
    },
    /// A value in a file is out of range or inconsistent.
    #[error("invalid value in {file}: {message}")]
    InvalidValue {
        /// The file name.
        file: &'static str,
        /// What is wrong.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `FareDataError`, as the readers of the data files return it.

    use crate::error::FareDataError;
    use crate::passes::PassCatalogue;
    use crate::price_model::seed_observations;

    /// The error for a file that does not parse names the file.
    #[test]
    fn a_file_that_does_not_parse_is_named() {
        let error = PassCatalogue::from_toml("as_of = ").unwrap_err();
        assert!(matches!(
            error,
            FareDataError::Invalid {
                file: "interrail_passes.toml",
                ..
            }
        ));
        assert!(
            error
                .to_string()
                .starts_with("invalid fare data in interrail_passes.toml")
        );
    }

    /// A value that a reader cannot use gives an error that says what is wrong.
    #[test]
    fn a_wrong_value_is_described() {
        let error = seed_observations("not json").unwrap_err();
        let FareDataError::InvalidValue { file, message } = error else {
            panic!("a line that is not JSON is a wrong value");
        };
        assert_eq!(file, "price_seed.jsonl");
        assert!(!message.is_empty());
    }
}
