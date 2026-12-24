//! What the user reads when a Device can't be created, and what to do about it.

#![forbid(unsafe_code)] // pure logic: the compiler guarantees no unsafe here

use pattie::Error;

/// Why creating `what` ("the microphone") failed, with the way out where there
/// is one, in the words of the Python and Node bindings.
pub fn create_error(what: &str, error: Error) -> String {
    let next = match error {
        Error::DriverNotInstalled => {
            ": install it once, as administrator, with `pattie-cli install <driver package folder>`"
        }
        Error::AudioServerUnavailable => {
            ": start it with `systemctl --user start pipewire pipewire-pulse wireplumber`"
        }
        Error::VersionMismatch => {
            concat!(
                ": install the driver released with pattie-cli ",
                env!("CARGO_PKG_VERSION")
            )
        }
        Error::DuplicateName => ": stop the app that has it, or pick another name",
        Error::TooManyDevices => ": stop an app that has one first",
        Error::Os(code) => {
            let reason = std::io::Error::from_raw_os_error(code);
            return format!("couldn't create {what}: {reason}");
        }
        _ => "", // its own message says what to do, or there's nothing to do
    };
    format!("couldn't create {what}: {error}{next}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_driver_says_how_to_install_it() {
        assert_eq!(
            create_error("the microphone", Error::DriverNotInstalled),
            "couldn't create the microphone: the Pattie driver is not installed: install it \
             once, as administrator, with `pattie-cli install <driver package folder>`"
        );
    }

    #[test]
    fn what_the_user_can_mend_comes_with_how() {
        for (error, how) in [
            (Error::AudioServerUnavailable, "`systemctl --user start"),
            (Error::VersionMismatch, env!("CARGO_PKG_VERSION")),
            (Error::DuplicateName, "pick another name"),
            (Error::TooManyDevices, "stop an app that has one"),
        ] {
            let shown = create_error("the microphone", error);
            assert!(shown.contains(how), "{shown}");
        }
    }

    #[test]
    fn an_error_that_says_what_to_do_is_shown_as_it_is() {
        assert_eq!(
            create_error("the speaker", Error::BadName),
            format!("couldn't create the speaker: {}", Error::BadName)
        );
    }

    #[test]
    fn an_operating_system_error_is_in_words() {
        let error = create_error("the microphone", Error::Os(2));
        assert!(error.ends_with("(os error 2)"), "{error}");
        assert!(error.len() > "couldn't create the microphone: (os error 2)".len());
    }
}
