//! Parse a trusted cjxl help report and reject unsupported requested options.
use std::collections::BTreeSet;

#[derive(Debug)]
pub struct EncoderCapabilities {
    flags: BTreeSet<String>,
    effort_11: bool,
}

impl EncoderCapabilities {
    pub fn parse(report: &str) -> Result<Self, &'static str> {
        if report.len() > 1_000_000 {
            return Err("Encoder help report is too large");
        }
        let bytes = report.as_bytes();
        let mut flags = BTreeSet::new();
        let mut i = 0;
        while i + 2 < bytes.len() {
            if bytes[i] == b'-' && bytes[i + 1] == b'-' && bytes[i + 2].is_ascii_lowercase() {
                let start = i;
                i += 3;
                while i < bytes.len()
                    && (bytes[i].is_ascii_lowercase()
                        || bytes[i].is_ascii_digit()
                        || bytes[i] == b'_'
                        || bytes[i] == b'-')
                {
                    i += 1;
                }
                flags.insert(report[start..i].to_owned());
            } else {
                i += 1;
            }
        }
        if report
            .split_whitespace()
            .any(|word| word.trim_end_matches(',') == "-x")
        {
            flags.insert("-x".into());
        }
        if !flags.contains("--effort") || !flags.contains("--distance") {
            return Err("Could not determine encoder capabilities");
        }
        let lower = report.to_ascii_lowercase();
        let effort_11 = lower
            .match_indices("--allow_expert_options")
            .any(|(index, _)| {
                lower[index..]
                    .chars()
                    .take(240)
                    .collect::<String>()
                    .contains("effort to 11")
            });
        Ok(Self { flags, effort_11 })
    }
    pub fn options(&self) -> Vec<String> {
        self.flags.iter().cloned().collect()
    }
    pub fn assert_supported(&self, args: &[String]) -> Result<(), String> {
        let missing: BTreeSet<_> = args
            .iter()
            .skip(2)
            .filter(|arg| arg.starts_with('-'))
            .map(|arg| arg.split('=').next().unwrap_or(arg))
            .filter(|flag| !self.flags.contains(*flag))
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "Selected encoder does not support {}",
                missing.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        if args.iter().any(|arg| arg == "--effort=11") && !self.effort_11 {
            return Err("Selected encoder does not advertise effort 11".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_options_and_expert_effort() {
        let c = EncoderCapabilities::parse(
            "--effort --distance --allow_expert_options permit effort to 11\n -x, option",
        )
        .unwrap();
        assert!(c
            .assert_supported(&["a".into(), "b".into(), "--effort=11".into(), "-x".into()])
            .is_ok());
        assert!(c
            .assert_supported(&["a".into(), "b".into(), "--missing=1".into()])
            .is_err());
    }
    #[test]
    fn rejects_incomplete_help_and_unadvertised_effort() {
        assert!(EncoderCapabilities::parse("--effort").is_err());
        let c = EncoderCapabilities::parse("--effort --distance").unwrap();
        assert!(c
            .assert_supported(&["a".into(), "b".into(), "--effort=11".into()])
            .is_err());
    }
    #[test]
    fn parses_bundled_encoder_help() {
        use std::{path::Path, sync::atomic::AtomicBool, time::Duration};
        let binary = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/cjxl.exe");
        if !binary.is_file() {
            return;
        }
        let output = crate::process_runner::run_tool(
            &binary,
            &["--help".into(), "-v".into(), "-v".into(), "-v".into()],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let c =
            EncoderCapabilities::parse(&format!("{}\n{}", output.stdout, output.stderr)).unwrap();
        assert!(c.options().contains(&"--distance".into()));
    }
}
