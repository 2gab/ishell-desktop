// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of `config.toml`: reading what this version uses, and changing one value
//! without touching anything else, comments included.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use ishell_proto::config::{
    GLYPHS, MAX_VIZ_FPS, MIN_VIZ_FPS, PLAYER_WALLPAPER, THEMES, VIZ_FPS, VIZ_STYLES, WALLPAPER,
    WALLPAPERS,
};
use toml::de::DeTable;
use toml::{Table, Value};

/// What this version reads. The other keys come in D15.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    pub theme: String,
    /// Of `[desktop]`, which Android keeps and doesn't use.
    pub glyphs: String,
    /// The style of the visualizer, or `off`.
    pub viz: String,
    /// Of `[desktop]`: how many frames of it a second has at most.
    pub viz_fps: u8,
    /// Behind every mode but the player, which has its own.
    pub wallpaper: String,
    pub player_wallpaper: String,
    /// Whether the visualizer goes over the wallpaper of the player.
    pub player_cava: bool,
    /// Whether the changes to a playlist become a commit by themselves.
    pub autosave: bool,
    /// After how many seconds with no other change.
    pub autosave_interval: u8,
    /// Whether what plays is recorded.
    pub history: bool,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            theme: THEMES[0].to_owned(),
            glyphs: GLYPHS[0].to_owned(),
            viz: VIZ_STYLES[0].to_owned(),
            viz_fps: VIZ_FPS,
            wallpaper: WALLPAPER.to_owned(),
            player_wallpaper: PLAYER_WALLPAPER.to_owned(),
            player_cava: false,
            autosave: true,
            autosave_interval: 30,
            history: true,
        }
    }
}

/// From 10 to 120, in steps of 10, as the stepper of ishell-android.
pub fn interval(seconds: i64) -> Option<u8> {
    let valid = (10..=120).contains(&seconds) && seconds % 10 == 0;
    u8::try_from(seconds).ok().filter(|_| valid)
}

pub fn fps(frames: i64) -> Option<u8> {
    let frames = u8::try_from(frames).ok()?;
    (MIN_VIZ_FPS..=MAX_VIZ_FPS)
        .contains(&frames)
        .then_some(frames)
}

/// The values, and what to tell about the ones that are not valid and got their default, and
/// about what is not read at all.
pub fn read(text: &str) -> Result<(Values, Vec<String>), String> {
    let document = parse(text)?;
    let mut warnings = Vec::new();
    let mut choice = |section: &str, key: &str, options: &[&str], default: &str| {
        let found = document.get(section).and_then(|section| section.get(key));
        match found {
            None => {}
            Some(Value::String(value)) if options.contains(&value.as_str()) => {
                return value.clone();
            }
            Some(_) => {
                warnings.push(format!("{section}.{key} inválido, usando {default}"));
            }
        }
        default.to_owned()
    };
    let mut values = Values {
        theme: choice("look", "theme", &THEMES, THEMES[0]),
        glyphs: choice("desktop", "glyphs", &GLYPHS, GLYPHS[0]),
        viz: choice("look", "viz", &VIZ_STYLES, VIZ_STYLES[0]),
        wallpaper: choice("look", "wallpaper", &WALLPAPERS, WALLPAPER),
        player_wallpaper: choice("look", "player_wallpaper", &WALLPAPERS, PLAYER_WALLPAPER),
        ..Values::default()
    };
    let find = |section, key| document.get(section).and_then(|table| table.get(key));
    for (section, key, value) in [
        ("playlist", "autosave", &mut values.autosave),
        ("history", "history", &mut values.history),
        ("look", "player_cava", &mut values.player_cava),
    ] {
        if let Some(found) = find(section, key) {
            match found.as_bool() {
                Some(on) => *value = on,
                None => warnings.push(format!("{section}.{key} inválido, usando {value}")),
            }
        }
    }
    // As on Android, the current name wins when the file has both.
    let mut names = ["autosave_interval", OLD_INTERVAL].into_iter();
    if let Some((name, found)) = names.find_map(|name| Some((name, find("playlist", name)?))) {
        match found.as_integer().and_then(interval) {
            Some(seconds) => values.autosave_interval = seconds,
            None => warnings.push(format!("playlist.{name} inválido, usando 30")),
        }
    }
    if let Some(found) = find("desktop", "viz_fps") {
        match found.as_integer().and_then(fps) {
            Some(frames) => values.viz_fps = frames,
            None => warnings.push(format!("desktop.viz_fps inválido, usando {VIZ_FPS}")),
        }
    }
    warnings.extend(ignored(&document));
    Ok((values, warnings))
}

/// The name of `autosave_interval` in the first versions of ishell-android, which still reads it.
const OLD_INTERVAL: &str = "intervalo";

/// Every key of the format, by its section: the ones of ishell-android are right even if this
/// version doesn't read them yet.
const KNOWN: [(&str, &[&str]); 6] = [
    (
        "look",
        &[
            "theme",
            "viz",
            "density",
            "cover",
            "wallpaper",
            "player_wallpaper",
            "player_cava",
            "wallpaper_dim",
            "lyrics_style",
            "font",
            "panes",
            "fullscreen",
        ],
    ),
    ("playlist", &["autosave", "autosave_interval"]),
    ("history", &["history"]),
    ("lock", &["lock_on_screen_off"]),
    ("profile", &["nick"]),
    ("desktop", &["glyphs", "viz_fps"]),
];

/// What the file has and nobody reads: a key of another section, or one that doesn't exist. And
/// the old name of a key, which is read.
fn ignored(document: &Table) -> Vec<String> {
    let section_of = |key: &str| {
        let mut sections = KNOWN.iter();
        sections.find_map(|(section, keys)| keys.contains(&key).then_some(*section))
    };
    let mut ignored = Vec::new();
    for (name, value) in document {
        let known = KNOWN.iter().find(|(section, _)| section == name);
        // A key may have anything in quotes, and this goes in one line.
        let shown = name.escape_debug();
        match (known, value.as_table()) {
            (Some((_, keys)), Some(table)) => {
                for key in table.keys().filter(|key| !keys.contains(&key.as_str())) {
                    if name == "playlist" && key == OLD_INTERVAL {
                        let text = format!("{key} é o nome antigo; use autosave_interval");
                        ignored.push(text);
                        continue;
                    }
                    let place = format!("{} em [{name}] é ignorado", key.escape_debug());
                    ignored.push(match section_of(key) {
                        Some(section) => format!("{place}; use [{section}]"),
                        None => format!("{place}; chave desconhecida"),
                    });
                }
            }
            (Some(_), None) => ignored.push(format!("{shown} é ignorado; use [{name}]")),
            (None, Some(_)) => {
                ignored.push(format!("[{shown}] é ignorada; seção desconhecida"));
            }
            (None, None) if name == "schema_version" => {}
            (None, None) => ignored.push(match section_of(name) {
                Some(section) => format!("{shown} fora de seção é ignorado; use [{section}]"),
                None => format!("{shown} fora de seção é ignorado; chave desconhecida"),
            }),
        }
    }
    ignored
}

/// A text with a key changed, and the line that the key is in, from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub text: String,
    pub line: u32,
}

/// The same text with another value in a key of this version. A key that isn't there goes to the
/// end of its section, and a section that isn't there to the end of the file.
pub fn with(text: &str, section: &str, key: &str, value: Value) -> Result<Changed, String> {
    let mut expected = parse(text)?;
    let document = DeTable::parse(text).map_err(|error| reason(text, &error))?;
    let table = document.get_ref().get(section);
    let table = table.and_then(|table| table.get_ref().as_table());
    // The words of this version have nothing to escape.
    let written = match &value {
        Value::String(word) => format!("\"{word}\""),
        Value::Boolean(on) => on.to_string(),
        Value::Integer(number) => number.to_string(),
        _ => return Err("tipo sem suporte".to_owned()),
    };
    let line_break = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let missing_break = |before: &str| match before {
        "" => "",
        text if text.ends_with('\n') => "",
        _ => line_break,
    };
    let (changed, at) = if let Some(current) = table.and_then(|table| table.get(key)) {
        let span = current.span();
        let changed = format!("{}{written}{}", &text[..span.start], &text[span.end..]);
        (changed, span.start)
    } else if let Some(header) = end_of_header(text, section) {
        let values = table.into_iter().flat_map(DeTable::values);
        let values = values.filter(|value| value.get_ref().as_table().is_none());
        let last = values.map(|value| value.span().end).max();
        let end = end_of_block(text, last.map_or(header, |last| line_end(text, last)));
        let (before, after) = text.split_at(end);
        let start = format!("{before}{}", missing_break(before));
        let changed = format!("{start}{key} = {written}{line_break}{after}");
        (changed, start.len())
    } else {
        let blank = if text.is_empty() { "" } else { line_break };
        let start = format!(
            "{text}{}{blank}[{section}]{line_break}",
            missing_break(text)
        );
        (format!("{start}{key} = {written}{line_break}"), start.len())
    };

    // The section may be written in ways that the above doesn't foresee, such as
    // `look = {}`. Better to refuse than to spoil the file.
    let unexpected = || format!("a seção {section} tem uma forma que não sei mudar");
    expected
        .entry(section)
        .or_insert_with(|| Value::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(unexpected)?
        .insert(key.to_owned(), value);
    match parse(&changed) {
        Ok(document) if document == expected => Ok(Changed {
            line: line_of(&changed, at),
            text: changed,
        }),
        _ => Err(unexpected()),
    }
}

/// The line that this byte is in, from 1.
fn line_of(text: &str, at: usize) -> u32 {
    let before = text.as_bytes()[..at].iter();
    before.filter(|byte| **byte == b'\n').count() as u32 + 1
}

/// Where the line after the one of this byte starts.
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |end| at + end + 1)
}

/// The comments right below the last key are of the section too, unless what they are right above
/// is the header of the next one.
fn end_of_block(text: &str, end: usize) -> usize {
    let mut after = end;
    for line in text[end..].split_inclusive('\n') {
        match line.trim_start().chars().next() {
            Some('#') => after += line.len(),
            Some('[') => return end,
            _ => break,
        }
    }
    after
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

    fn with_theme(text: &str, theme: &str) -> Result<String, String> {
        let changed = with(text, "look", "theme", Value::String(theme.to_owned()));
        changed.map(|changed| changed.text)
    }

    fn theme(text: &str) -> String {
        read(text).unwrap().0.theme
    }

    #[test]
    fn what_is_missing_has_its_default() {
        for text in ["", "schema_version = 1\n", "[look]\ncover = \"ascii\"\n"] {
            assert_eq!(read(text), Ok((Values::default(), Vec::new())), "{text}");
        }
        let text = "[look]\ntheme = \"nord\"\n[desktop]\nglyphs = \"ascii\"\n";
        let (values, warnings) = read(text).unwrap();
        assert_eq!((&*values.theme, &*values.glyphs), ("nord", "ascii"));
        assert_eq!(warnings, [""; 0]);
    }

    #[test]
    fn what_nobody_reads_is_told() {
        let warnings = |text: &str| read(text).unwrap().1;
        for (text, expected) in [
            (
                "[look]\nglyphs = \"nerd\"\n",
                "glyphs em [look] é ignorado; use [desktop]",
            ),
            (
                "[desktop]\ntheme = \"nord\"\n",
                "theme em [desktop] é ignorado; use [look]",
            ),
            (
                "[look]\ntema = \"nord\"\n",
                "tema em [look] é ignorado; chave desconhecida",
            ),
            (
                "glyphs = \"nerd\"\n",
                "glyphs fora de seção é ignorado; use [desktop]",
            ),
            (
                "nada = 1\n",
                "nada fora de seção é ignorado; chave desconhecida",
            ),
            (
                "[visual]\ntheme = \"nord\"\n",
                "[visual] é ignorada; seção desconhecida",
            ),
            ("look = 1\n", "look é ignorado; use [look]"),
            (
                "[look]\n\"a\\u001b\" = 1\n",
                "a\\u{1b} em [look] é ignorado; chave desconhecida",
            ),
        ] {
            assert_eq!(warnings(text), [expected], "{text}");
            assert_eq!(read(text).unwrap().0, Values::default(), "{text}");
        }
        // The rest of the file counts.
        let text = "[look]\nglyphs = \"nerd\"\ntheme = \"nord\"\n";
        assert_eq!(theme(text), "nord");
    }

    #[test]
    fn the_old_name_of_the_interval_is_read_as_on_android() {
        let old = "intervalo é o nome antigo; use autosave_interval";
        for (text, seconds, expected) in [
            ("intervalo = 60\n", 60, vec![old]),
            // The current name wins, whatever the order.
            ("intervalo = 60\nautosave_interval = 90\n", 90, vec![old]),
            (
                "intervalo = 7\n",
                30,
                vec!["playlist.intervalo inválido, usando 30", old],
            ),
        ] {
            let (values, warnings) = read(&format!("[playlist]\n{text}")).unwrap();
            assert_eq!(values.autosave_interval, seconds, "{text}");
            assert_eq!(warnings, expected, "{text}");
        }
        // Changing it writes the current name, which is the one that counts from then on.
        let text = "[playlist]\nintervalo = 60\n";
        let changed = with(text, "playlist", "autosave_interval", Value::Integer(90));
        assert_eq!(
            read(&changed.unwrap().text).unwrap().0.autosave_interval,
            90
        );
    }

    /// The same file is of both, and the desktop doesn't complain of what is only for Android.
    #[test]
    fn the_keys_of_android_are_known() {
        let text = concat!(
            "schema_version = 1\n",
            "[look]\ntheme = \"nord\"\nviz = \"bars\"\ndensity = \"compact\"\n",
            "cover = \"pixel\"\nwallpaper = \"image\"\nplayer_wallpaper = \"system\"\n",
            "player_cava = true\nwallpaper_dim = 40\nlyrics_style = \"x\"\nfont = 14\n",
            "panes = 80\nfullscreen = true\n",
            "[playlist]\nautosave = true\nautosave_interval = 60\n",
            "[history]\nhistory = true\n[lock]\nlock_on_screen_off = true\n",
            "[profile]\nnick = \"ana\"\n[desktop]\nglyphs = \"nerd\"\nviz_fps = 30\n",
        );
        assert_eq!(read(text).unwrap().1, [""; 0]);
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
    fn the_autosave_is_a_boolean_and_a_step() {
        let autosave = |text: &str| {
            let (values, warnings) = read(&format!("[playlist]\n{text}")).unwrap();
            (values.autosave, values.autosave_interval, warnings.len())
        };
        assert_eq!(autosave(""), (true, 30, 0));
        let text = "autosave = false\nautosave_interval = 120\n";
        assert_eq!(autosave(text), (false, 120, 0));
        let text = "autosave = \"off\"\nautosave_interval = 15\n";
        assert_eq!(autosave(text), (true, 30, 2));
    }

    #[test]
    fn the_history_is_on_unless_it_is_off() {
        let history = |text: &str| {
            let (values, warnings) = read(text).unwrap();
            (values.history, warnings.join(" "))
        };
        assert_eq!(history(""), (true, String::new()));
        let text = "[history]\nhistory = false\n";
        assert_eq!(history(text), (false, String::new()));
        let warning = "history.history inválido, usando true".to_owned();
        assert_eq!(history("[history]\nhistory = 0\n"), (true, warning));
    }

    #[test]
    fn the_visualizer_and_the_wallpapers_have_the_values_of_android() {
        let look = |text: &str| read(&format!("[look]\n{text}")).unwrap();
        let (values, warnings) = look(
            "viz = \"wave\"\nwallpaper = \"image\"\nplayer_wallpaper = \"none\"\nplayer_cava = true\n",
        );
        assert_eq!(values.viz, "wave");
        // Not drawn here, but it is not wrong: the file may come from Android.
        assert_eq!(values.wallpaper, "image");
        assert_eq!(values.player_wallpaper, "none");
        assert!(values.player_cava);
        assert_eq!(warnings, [""; 0]);
        let (values, warnings) = look("viz = \"full\"\nwallpaper = 3\nplayer_wallpaper = \"x\"\n");
        assert_eq!(values, Values::default());
        let expected = [
            "look.viz inválido, usando bars",
            "look.wallpaper inválido, usando none",
            "look.player_wallpaper inválido, usando cava",
        ];
        assert_eq!(warnings, expected);
    }

    #[test]
    fn the_frames_of_the_visualizer_have_a_limit() {
        let frames = |text: &str| {
            let (values, warnings) = read(&format!("[desktop]\n{text}")).unwrap();
            (values.viz_fps, warnings.len())
        };
        assert_eq!(frames(""), (30, 0));
        assert_eq!(frames("viz_fps = 5\n"), (5, 0));
        assert_eq!(frames("viz_fps = 60\n"), (60, 0));
        for wrong in ["4", "61", "316", "-30", "\"30\""] {
            assert_eq!(frames(&format!("viz_fps = {wrong}\n")), (30, 1), "{wrong}");
        }
    }

    #[test]
    fn another_section_has_its_own_values() {
        let before = "[playlist]\nautosave = true # sempre\n[look]\n";
        let after = with(before, "playlist", "autosave", Value::Boolean(false)).unwrap();
        let expected = "[playlist]\nautosave = false # sempre\n[look]\n";
        assert_eq!((&*after.text, after.line), (expected, 2));
        let value = Value::Integer(60);
        let after = with(&after.text, "playlist", "autosave_interval", value).unwrap();
        let expected = "[playlist]\nautosave = false # sempre\nautosave_interval = 60\n[look]\n";
        assert_eq!((&*after.text, after.line), (expected, 3));
    }

    #[test]
    fn a_new_key_goes_to_the_end_of_its_section() {
        for (before, after, line) in [
            (
                "[look]\nviz = \"off\" # nada\n\n# a playlist\n[playlist]\nautosave = true\n",
                "[look]\nviz = \"off\" # nada\ntheme = \"nord\"\n\n# a playlist\n[playlist]\nautosave = true\n",
                3,
            ),
            // A key that is commented out is still of the section.
            (
                "[look]\nviz = \"off\"\n# cover = \"full\"\n\n[playlist]\n",
                "[look]\nviz = \"off\"\n# cover = \"full\"\ntheme = \"nord\"\n\n[playlist]\n",
                4,
            ),
            // What is right above a header is about what comes after it.
            (
                "[look]\nviz = \"off\"\n# salva sozinho\n[playlist]\n",
                "[look]\nviz = \"off\"\ntheme = \"nord\"\n# salva sozinho\n[playlist]\n",
                3,
            ),
            (
                "[look]\nx = [\n  1,\n]\nviz = \"off\"",
                "[look]\nx = [\n  1,\n]\nviz = \"off\"\ntheme = \"nord\"\n",
                6,
            ),
            (
                "[look]\r\nviz = \"off\"\r\n",
                "[look]\r\nviz = \"off\"\r\ntheme = \"nord\"\r\n",
                3,
            ),
        ] {
            let changed = with(before, "look", "theme", Value::String("nord".to_owned()));
            let changed = changed.unwrap();
            assert_eq!((&*changed.text, changed.line), (after, line));
        }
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
                "# meu\n[look] # aparência\nviz = \"wave\"\ntheme = \"nord\"\n",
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
