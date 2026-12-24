//! Printing to a reader who may leave: `pattie-cli speaker "Out" | head -1`.

#![forbid(unsafe_code)] // plain printing: the compiler guarantees no unsafe here

use std::io::Write;

/// Prints a line, as `println!` does, but returns false instead of panicking
/// once nobody reads stdout. A panic would stop an install half-way (ADR 0016).
pub fn say(text: &str) -> bool {
    line(&mut std::io::stdout(), text)
}

/// `say` for stderr: `eprintln!` panics too, and the exit code would be lost.
pub fn complain(text: &str) -> bool {
    line(&mut std::io::stderr(), text)
}

/// In one write, so that the help reaches `head -1` whole or not at all.
fn line(to: &mut dyn Write, text: &str) -> bool {
    to.write_all(format!("{text}\n").as_bytes())
        .and_then(|()| to.flush())
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    /// A pipe whose reader has gone.
    struct Closed;

    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(Error::from(ErrorKind::BrokenPipe))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_line_is_written_with_its_newline() {
        let mut to = Vec::new();
        assert!(line(&mut to, "gap 480 frames"));
        assert_eq!(to, b"gap 480 frames\n");
    }

    #[test]
    fn a_reader_who_left_is_reported_not_a_panic() {
        assert!(!line(&mut Closed, "written 480 frames"));
    }
}
