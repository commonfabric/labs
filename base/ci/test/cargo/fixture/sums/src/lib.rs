mod extra;

pub use extra::double;

/// The sum of two numbers.
pub fn add(a: u32, b: u32) -> u32 {
    a + b
}

/// A function no test calls.
pub fn unused(a: u32) -> u32 {
    a * 3
}

/// Appends `name` to the file `SUMS_LOG` names, where it names one.
pub fn log(name: &str) {
    if let Ok(file) = std::env::var("SUMS_LOG") {
        use std::io::Write;
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .unwrap();
        writeln!(log, "{name}").unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        log("adds");
        assert_eq!(add(2, 3), 5);
    }

    #[test]
    fn doubles() {
        log("doubles");
        assert_eq!(double(4), 8);
    }

    #[test]
    fn fails_when_asked() {
        log("fails_when_asked");
        assert!(std::env::var_os("SUMS_FAIL").is_none(), "asked to fail");
    }

    #[test]
    fn reads_its_manifest_directory() {
        log("reads_its_manifest_directory");
        let directory = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        assert!(
            std::path::Path::new(&directory)
                .join("Cargo.toml")
                .is_file()
        );
    }

    #[test]
    fn waits_where_asked() {
        log("waits_where_asked");
        // Writing to a named pipe blocks until something reads it, and the
        // reader is what stops the run.
        if let Some(pipe) = std::env::var_os("SUMS_WAIT") {
            std::fs::write(pipe, "waiting\n").unwrap();
            loop {
                std::thread::park();
            }
        }
    }

    #[test]
    #[ignore]
    fn ignored() {
        log("ignored");
    }
}
