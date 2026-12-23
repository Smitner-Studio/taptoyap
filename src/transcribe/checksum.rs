//! A model file is checked before it is loaded: transcribe.cpp trusts what a model says of itself,
//! so a changed one can write outside its memory. The check catches a file that was changed or
//! came damaged. It does not stop a program that can write the file at the moment it loads.

use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// The models of `nix/models.nix`, whatever their file is called.
const PINNED: [&str; 3] = [
    "06fc9923c09fb3ae878ea12c34d1be3ed18fad039ab14b4b045c7b6c40af56b2", // Whisper large-v3-turbo
    "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89", // Cohere Transcribe 2.0 Nano
    "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7", // Parakeet TDT 0.6B v3
];

/// Refuse the model at `path` unless it is a pinned one or `own`, the checksum the person gave for
/// a model of theirs. The Mac app takes pinned ones alone: it holds the microphone and may type,
/// and any program of the person's can write the config.
pub fn check(path: &Path, own: Option<&str>) -> Result<()> {
    let sum = sha256(path).map_err(|e| Error::new(format!("engine: {}: {e}", path.display())))?;
    let known = PINNED.contains(&sum.as_str());
    if known || (!crate::signed_as_app() && own.is_some_and(|own| own.eq_ignore_ascii_case(&sum))) {
        return Ok(());
    }
    let why = if crate::signed_as_app() {
        "the Mac app loads only the models it knows".to_string()
    } else {
        format!("if you trust it, set engine.model_sha256 = \"{sum}\"")
    };
    Err(Error::new(format!(
        "engine: {} is not a model this version knows, or it was changed: {why}",
        path.display()
    )))
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let (mut hash, mut chunk) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut chunk)? {
            0 => break,
            n => hash.update(&chunk[..n]),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_nobody_vouched_for_is_refused_and_one_with_its_checksum_is_taken() {
        let path = std::env::temp_dir().join(format!("taptoyap-model-{}", std::process::id()));
        std::fs::write(&path, "abc").unwrap();
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let refused = check(&path, None).unwrap_err().to_string();
        assert!(refused.contains(sum), "{refused}");
        assert!(check(&path, Some(PINNED[0])).is_err());
        check(&path, Some(&sum.to_uppercase())).unwrap();
        // One changed byte and the same checksum no longer passes.
        std::fs::write(&path, "abd").unwrap();
        assert!(check(&path, Some(sum)).is_err());
        // The engine asks before it loads: transcribe.cpp never sees the file.
        let mut cfg = crate::config::Config::default();
        cfg.engine.model = Some(path.display().to_string());
        let refused = crate::transcribe::build(&cfg).err().unwrap().to_string();
        assert!(
            refused.contains("not a model this version knows"),
            "{refused}"
        );
        std::fs::remove_file(&path).unwrap();
        assert!(check(&path, Some(sum)).is_err(), "no file");
    }

    #[test]
    fn the_pinned_checksums_are_the_ones_nix_fetches_and_the_readme_names() {
        let read =
            |f| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(f)).unwrap();
        let nix = read("nix/models.nix");
        for sum in PINNED {
            assert!(nix.contains(&format!("sha256 = \"{sum}\"")), "{sum}");
        }
        assert_eq!(nix.matches("sha256 = \"").count(), PINNED.len());
        // Whisper and Cohere, which its install text fetches.
        for sum in &PINNED[..2] {
            assert!(read("README.md").contains(sum), "{sum}");
        }
    }
}
