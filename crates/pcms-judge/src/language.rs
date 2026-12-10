use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

fn yes() -> bool {
    true
}

/// How to compile and run sources of one language. See `languages.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    /// File name the source gets in the work directory.
    pub source: String,
    pub compile: Option<Vec<String>>,
    pub run: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub limit_address_space: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LanguageFile {
    language: Vec<Language>,
}

#[derive(Debug, Clone)]
pub struct Languages(Vec<Language>);

impl Languages {
    /// The table compiled into the binary.
    pub fn builtin() -> Languages {
        Languages::parse(include_str!("../languages.toml")).expect("built-in languages are valid")
    }

    pub fn load(path: &Path) -> Result<Languages> {
        let text =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Languages::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Languages> {
        let file: LanguageFile = toml::from_str(text)?;
        let mut ids = HashSet::new();
        let mut extensions = HashSet::new();
        for language in &file.language {
            if !ids.insert(language.id.as_str()) {
                bail!("language id `{}` is defined twice", language.id);
            }
            if language.run.is_empty() || language.compile.as_ref().is_some_and(Vec::is_empty) {
                bail!("language `{}` has an empty command", language.id);
            }
            if language.source.contains('/') || language.source.is_empty() {
                bail!(
                    "language `{}`: `source` must be a plain file name",
                    language.id
                );
            }
            for extension in &language.extensions {
                if !extensions.insert(extension.as_str()) {
                    bail!("extension `{extension}` belongs to more than one language");
                }
            }
        }
        if file.language.is_empty() {
            bail!("no languages are defined");
        }
        Ok(Languages(file.language))
    }

    pub fn for_source(&self, source: &Path) -> Option<&Language> {
        let extension = source.extension()?.to_str()?;
        self.0
            .iter()
            .find(|language| language.extensions.iter().any(|e| e == extension))
    }

    /// Like [`Languages::for_source`], with an error that names the file.
    pub fn require(&self, source: &Path) -> Result<&Language> {
        self.for_source(source)
            .with_context(|| format!("no language is configured for {}", source.display()))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Language> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_table_resolves_by_extension() {
        let languages = Languages::builtin();
        assert_eq!(languages.for_source(Path::new("a/b.cc")).unwrap().id, "cpp");
        assert_eq!(
            languages.for_source(Path::new("x.java")).unwrap().source,
            "Main.java"
        );
        assert!(languages.for_source(Path::new("x.unknown")).is_none());
        assert!(languages.for_source(Path::new("noextension")).is_none());
    }

    #[test]
    fn rejects_duplicates_and_empty_commands() {
        let one = r#"
            [[language]]
            id = "a"
            name = "A"
            extensions = ["x"]
            source = "s.x"
            run = ["./s"]
        "#;
        assert!(Languages::parse(one).is_ok());
        assert!(Languages::parse(&format!("{one}{one}")).is_err());
        assert!(Languages::parse(&one.replace("[\"./s\"]", "[]")).is_err());
        assert!(Languages::parse(&one.replace("s.x", "../s.x")).is_err());
        assert!(Languages::parse("").is_err());
    }
}
