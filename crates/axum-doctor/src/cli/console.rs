use std::fmt::Arguments;
use std::io::{self, ErrorKind, Write};

use crate::{DoctorError, DoctorResult};

macro_rules! outln {
    ($($text:tt)*) => {
        $crate::cli::console::write_stdout(format_args!("{}\n", format_args!($($text)*)))
    };
}

macro_rules! errln {
    ($($text:tt)*) => {
        $crate::cli::console::write_stderr(format_args!("{}\n", format_args!($($text)*)))
    };
}

pub(super) use {errln, outln};

pub(super) fn write_stdout(text: Arguments<'_>) -> DoctorResult<()> {
    write_unless_closed(io::stdout().lock(), "stdout", text)
}

pub(super) fn write_stderr(text: Arguments<'_>) -> DoctorResult<()> {
    write_unless_closed(io::stderr().lock(), "stderr", text)
}

fn write_unless_closed(
    mut stream: impl Write,
    name: &str,
    text: Arguments<'_>,
) -> DoctorResult<()> {
    match stream.write_fmt(text).and_then(|()| stream.flush()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(DoctorError::Io {
            message: format!("failed to write to {name}"),
            source: error.to_string(),
        }),
        _ => Ok(()),
    }
}
