// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of `config.toml`: reading what this version uses, and changing one value
//! without touching anything else, comments included.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use ishell_proto::config::{GLYPHS, THEMES};
use serde::Deserialize;
use toml::{Spanned, Table, Value};

/// What this version reads. The other keys come in D15.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    pub theme: String,
    /// Of `[desktop]`, which Android keeps and doesn't use.
    pub glyphs: String,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            theme: THEMES[0].to_owned(),
            glyphs: GLYPHS[0].to_owned(),
        }
    }
}

/// The values, and what to tell about the ones that are not valid and got their default.
pub fn read(text: &str) -> Result<(Values, Vec<String>), String> {
    let document = parse(text)?;
    let mut warnings = Vec::new();
    let mut choice = |section: &str, key: &str, options: &[&str]| {
        let found = document.get(section).and_then(|section| section.get(key));
        match found {
            None => {}
            Some(Value::String(value)) if options.contains(&value.as_str()) => {
                return value.clone();
            }
            Some(_) => {
                let default = options[0];
                warnings.push(format!("{section}.{key} inválido, usando {default}"));
            }
        }
        options[0].to_owned()
    };
    let values = Values {
        theme: choice("look", "theme", &THEMES),
        glyphs: choice("desktop", "glyphs", &GLYPHS),
    };
    Ok((values, warnings))
}

/// The same text with another theme.
pub fn with_theme(text: &str, theme: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Document {
        look: Option<Look>,
    }
    #[derive(Deserialize)]
    struct Look {
        theme: Option<Spanned<Value>>,
    }

    let mut expected = parse(text)?;
    let document: Document = toml::from_str(text).map_err(|error| reason(text, &error))?;
    let current = document.look.and_then(|look| look.theme);
    // The names of the themes have nothing to escape.
    let changed = if let Some(current) = current {
        let span = current.span();
        format!("{}\"{theme}\"{}", &text[..span.start], &text[span.end..])
    } else if let Some(end) = end_of_header(text, "look") {
        let (before, after) = text.split_at(end);
        let line_break = if before.ends_with('\n') { "" } else { "\n" };
        format!("{before}{line_break}theme = \"{theme}\"\n{after}")
    } else {
        let line_break = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let blank = if text.is_empty() { "" } else { "\n" };
        format!("{text}{line_break}{blank}[look]\ntheme = \"{theme}\"\n")
    };

    // `look` may be written in ways that the above doesn't foresee, such as
    // `look = {}`. Better to refuse than to spoil the file.
    let unexpected = || "a seção look tem uma forma que não sei mudar".to_owned();
    expected
        .entry("look")
        .or_insert_with(|| Value::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(unexpected)?
        .insert("theme".to_owned(), Value::String(theme.to_owned()));
    match parse(&changed) {
        Ok(document) if document == expected => Ok(changed),
        _ => Err(unexpected()),
    }
}

/// Where the line after `[name]` starts.
fn end_of_header(text: &str, name: &str) -> Option<usize> {
    let mut end = 0;
    text.split_inclusive('\n').find_map(|line| {
        end += line.len();
        let header = line.trim_start().strip_prefix('[')?;
        let (header, _) = header.split_once(']')?;
        (header.trim() == name).then_some(end)
    })
}

fn parse(text: &str) -> Result<Table, String> {
    text.parse::<Table>().map_err(|error| reason(text, &error))
}

/// The error of the library has a drawing of the line, and this has to fit in one.
fn reason(text: &str, error: &toml::de::Error) -> String {
    match error.span().and_then(|span| text.get(..span.start)) {
        Some(before) => format!("linha {}", before.matches('\n').count() + 1),
        None => "não é TOML".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(text: &str) -> String {
        read(text).unwrap().0.theme
    }

    #[test]
    fn what_is_missing_has_its_default() {
        for text in ["", "schema_version = 1\n", "[look]\nviz = \"wave\"\n"] {
            assert_eq!(read(text), Ok((Values::default(), Vec::new())), "{text}");
        }
        let text = "[look]\ntheme = \"nord\"\n[desktop]\nglyphs = \"ascii\"\n";
        let (values, warnings) = read(text).unwrap();
        assert_eq!((&*values.theme, &*values.glyphs), ("nord", "ascii"));
        assert_eq!(warnings, [""; 0]);
    }

    #[test]
    fn what_is_wrong_is_told() {
        let (values, warnings) = read("[look]\ntheme = \"x\"\n[desktop]\nglyphs = 1\n").unwrap();
        assert_eq!(values, Values::default());
        let expected = [
            "look.theme inválido, usando ishell",
            "desktop.glyphs inválido, usando unicode",
        ];
        assert_eq!(warnings, expected);
        assert_eq!(read("a = 1\n[look\n"), Err("linha 2".to_owned()));
    }

    #[test]
    fn a_new_theme_changes_nothing_else() {
        let cases = [
            ("", "[look]\ntheme = \"nord\"\n"),
            (
                "schema_version = 1\n",
                "schema_version = 1\n\n[look]\ntheme = \"nord\"\n",
            ),
            ("a = 1", "a = 1\n\n[look]\ntheme = \"nord\"\n"),
            (
                "# meu\n[look] # aparência\nviz = \"wave\"\n",
                "# meu\n[look] # aparência\ntheme = \"nord\"\nviz = \"wave\"\n",
            ),
            ("[look]", "[look]\ntheme = \"nord\"\n"),
            (
                "[look]\n  theme = 'gruvbox'   # o de sempre\n[x]\ntheme = \"y\"\n",
                "[look]\n  theme = \"nord\"   # o de sempre\n[x]\ntheme = \"y\"\n",
            ),
            ("look.theme = 3\n", "look.theme = \"nord\"\n"),
            ("look = {theme = \"x\"}\n", "look = {theme = \"nord\"}\n"),
        ];
        for (before, after) in cases {
            assert_eq!(with_theme(before, "nord").as_deref(), Ok(after), "{before}");
            assert_eq!(theme(after), "nord");
        }
    }

    #[test]
    fn what_it_does_not_understand_is_refused() {
        for text in [
            "look = {}\n",
            "look = 1\n",
            "a = \n",
            "x = \"\"\"\n[look]\n\"\"\"\n",
        ] {
            assert!(with_theme(text, "nord").is_err(), "{text}");
        }
    }
}
