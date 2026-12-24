use std::path::Path;

use serde::Deserialize;

use crate::error::Error;
use crate::provider::Patches;

#[derive(Default, Deserialize)]
struct ProvidersDoc {
    #[serde(default)]
    providers: Patches,
}

pub fn read_patches(file: &Path) -> Result<Patches, Error> {
    let text = read_or_empty(file)?;
    parse_patches(&text, file)
}

fn parse_patches(text: &str, file: &Path) -> Result<Patches, Error> {
    let doc: ProvidersDoc = toml::from_str(text).map_err(|e| Error::Config {
        path: file.to_owned(),
        msg: e.to_string(),
    })?;
    Ok(doc.providers)
}

fn read_or_empty(file: &Path) -> Result<String, Error> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(Error::Config {
            path: file.to_owned(),
            msg: e.to_string(),
        }),
    }
}
