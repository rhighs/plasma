use std::path::PathBuf;

use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Register {
    #[default]
    Casual,
    Neutral,
    Formal,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Detail {
    #[default]
    Short,
    Normal,
    Detailed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wording {
    pub register: Register,
    pub detail: Detail,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    register: Option<Register>,
    detail: Option<Detail>,
}

impl Wording {
    pub fn apply(&mut self, patch: Patch) {
        self.register = patch.register.unwrap_or(self.register);
        self.detail = patch.detail.unwrap_or(self.detail);
    }

    pub fn load(layers: &[PathBuf]) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Config {
            wording: Option<Patch>,
        }

        let mut wording = Self::default();
        for layer in layers {
            let file = layer.join("config.toml");
            let text = match std::fs::read_to_string(&file) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("{}: {e}", file.display())),
            };
            let config: Config =
                toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
            if let Some(patch) = config.wording {
                wording.apply(patch);
            }
        }
        Ok(wording)
    }

    pub fn label(self) -> String {
        let register = match self.register {
            Register::Casual => "casual",
            Register::Neutral => "neutral",
            Register::Formal => "formal",
        };
        let detail = match self.detail {
            Detail::Short => "short",
            Detail::Normal => "normal",
            Detail::Detailed => "detailed",
        };
        format!("{register}, {detail}")
    }

    pub(crate) fn instructions(self) -> String {
        let register = match self.register {
            Register::Casual => {
                "Use everyday words and contractions, not jargon or corporate phrasing."
            }
            Register::Neutral => "Use plain, matter-of-fact language; avoid slang and jargon.",
            Register::Formal => {
                "Use professional, measured language with simple words; not more jargon."
            }
        };
        let detail = match self.detail {
            Detail::Short => {
                "Routine replies: at most 3 short sentences—what works and what's left. Skip paths/test lists unless needed or asked. No repeated recap."
            }
            Detail::Normal => {
                "Give the result and enough context to use it. Include only relevant implementation and verification details; no repeated recap."
            }
            Detail::Detailed => {
                "Give the result, explanation, implementation and verification details. Organize longer answers for easy scanning; no repeated recap."
            }
        };
        format!(
            "# Wording\nChat only. Keep facts, exact names and warnings; explicit requests override this style.\n{register}\n{detail}"
        )
    }
}
